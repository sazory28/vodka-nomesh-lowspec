#![allow(dead_code)]
//! A stand-in for the indirect light the title traces rays for.
//!
//! With the ray-tracing structure builder off (`crate::pipeline::builder_runs`)
//! the title's rays find nothing. Its program that resolves the diffuse light
//! of its screen probes (`CS_ScreenProbes_TemporalResolve_*`) then leaves the
//! sky's light outdoors, nothing indoors (walls are black where no lamp or
//! sun reaches) and, in blocks of the picture's tiles, what the probes'
//! memory held. Right after that program the light is raised to an estimate
//! and bounded by a multiple of it.
//!
//! That a stand-in can be put there, and in which of the program's images,
//! is beloooo's find (VIctory-Belobug-AMD, 06031237, 4f45ab88, cd9f78ce,
//! GPL-3.0-or-later), which puts a constant there, shaded in creases from the
//! scene's depth. The estimate here is worked out from the frame instead, so
//! it follows the hour, the room and its lamps by itself: the light the
//! visible surfaces send out (the title keeps it for its own screen traces:
//! `CS_CacheScreenSpaceRadiance`, the frame before) is averaged in 64x36
//! cells, and every point gets the mean of the cells weighted by the share of
//! its surroundings they cover, as a directional value (first-order harmonics
//! at 160x90 points, taken between them by depth). Non-RT diffuse uses
//! 80x45 spatial probes; optional history tracing is experimental.
//!
//! What it assumes: what is not on screen sends out what is (with a slow
//! mean of the last seconds, so that turning into a dark corner is not black
//! at once). No occlusion but the creases'.
//!
//! With the builder running the title's rays find something and its traced
//! diffuse light is its own; but while the structures its rays walk are
//! partly wrong, that light flickers and goes black indoors (walls and
//! ceilings under lit lamps). `LARP_AMBIENT_RT=<least>,<most>` (off by
//! default, [`rt_band`]) keeps the diffuse stand-in on with rays too, and
//! keeps what the resolve left between `least` and `most` times the
//! estimate (`LARP_AMBIENT`'s share: without one, or with a constant,
//! the band does nothing); reflections and the air stay the title's then,
//! and `LARP_PROBE_NEUTRAL` does not replace the traced light.
//! From avatarmanz/VIctory-7900XTX 77137b9 and 126acb3 (GPL-3.0-or-later),
//! which ships it at 0.7,1.5.
//!
//! `LARP_AMBIENT`:
//! - unset or `0`/`off`: the title's own output.
//! - a number: that share of the estimate (1: all of it).
//! - `constant:<level>`: the constant, as beloooo's fork has it.
//!
//! `LARP_PROBE_NEUTRAL=<level>` replaces diffuse screen-probe light with
//! neutral irradiance (positive finite, capped at 2; unset/0: unchanged).
//! This opt-in workaround removes stale flashing colour and valid indirect
//! colour alike. It follows only direct, nonempty diffuse resolves, requires
//! the existing stand-in to be enabled, and does not read depth or UI pixels.
//!
//! `LARP_AMBIENT_SHADE=<strength>,<radius in metres>` sets the creases.
//! `LARP_AMBIENT_ONCE=1`: one bounce of the title's own light, without the
//! stand-in's light coming back to it ([`once`]).
//!
//! The air of a room is lit by the same probes: without rays they hold the
//! sky's light indoors too, a brown veil at sunset. `LARP_AMBIENT_AIR`
//! bounds what the air scatters by a multiple of the light around.
//!
//! Reflections are traced too, at half the picture's size: rays the
//! title's screen-space march resolves (`CS_ResolveScreenSpace`) take the
//! light seen on screen; the others go to the structures, find nothing, and
//! `CS_RayMiss` gives each the sky's light from the sky's cube maps (in a
//! cutscene frame, capture haze2: 10 to 30 against 0.01 to 0.1 for the room
//! the eyes and floors are in, and blue). `LARP_AMBIENT_SPECULAR` puts in,
//! right after that program, the same estimate taken along the reflected
//! direction ([`Role::Miss`]); the screen-space resolve that comes next
//! still writes what it found over it.

use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::s;

use crate::host::{HostList, host};

/// Programs of the title the stand-in follows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Role {
    /// Resolves the diffuse light.
    Resolve,
    /// Keeps the light visible surfaces send out.
    Radiance,
    /// Adds the lamps' light to what the air scatters (the last program
    /// that writes that volume before it is summed up along the view).
    Air,
    /// Filters the light transparent surfaces and particles get, a volume
    /// before the eye (`CS_SpatialFilterAlpha`, the last program that writes
    /// it; `LARP_AMBIENT_ALPHA`).
    Alpha,
    /// Gives the reflection rays that found nothing the sky's light
    /// (`CS_RayMiss`, not `CS_RayMiss_Volumetrics` nor the screen probes').
    Miss,
}

pub(crate) fn output_view_valid(role: Role, dimension: u32, format: u32, width: u64, height: u32, slices: u16, samples: u32, view: Option<[u32; 10]>) -> bool {
    if width == 0 || width > u64::from(u32::MAX) || height == 0 || slices == 0 || samples != 1 {
        return false;
    }
    let volume = matches!(role, Role::Air | Role::Alpha);
    if dimension != (if volume { 4 } else { 3 }) || (!volume && slices != 1) {
        return false;
    }
    let compatible = match role {
        Role::Resolve => format == 42,
        Role::Radiance => format == 26,
        Role::Miss | Role::Air | Role::Alpha => matches!(format, 2 | 10 | 26),
    };
    if !compatible {
        return false;
    }
    view.is_none_or(|v| {
        crate::resource::pc_format(v[0]) == format && v[1] == (if volume { 8 } else { 4 }) && v[2] == 0 && v[3] == 0
            && (!volume || v[4] == u32::MAX || v[4] == u32::from(slices))
    })
}

pub(crate) fn spec_output_view_valid(
    expected_format: u32,
    dimension: u32,
    format: u32,
    width: u64,
    height: u32,
    slices: u16,
    samples: u32,
    view: Option<[u32; 10]>,
) -> bool {
    if width == 0 || width > u64::from(u32::MAX) || height == 0 || slices != 1 || samples != 1 {
        return false;
    }
    if dimension != 3 || format != expected_format {
        return false;
    }
    view.is_none_or(|v| crate::resource::pc_format(v[0]) == expected_format && v[1] == 4 && v[2] == 0 && v[3] == 0)
}

#[cfg(test)]
#[test]
fn output_views_match_native_ambient_shader_types() {
    let check = |role, dim, fmt, slices, v| output_view_valid(role, dim, fmt, 1920, 1080, slices, 1, v);
    for (role, format) in [(Role::Resolve, 42), (Role::Radiance, 26), (Role::Miss, 26)] {
        assert!(check(role, 3, format, 1, None));
        assert!(!check(role, 4, format, 1, None));
        assert!(!check(role, 3, format, 2, None));
        assert!(!check(role, 3, 28, 1, None));
        let mut v = [0; 10];
        v[0] = format;
        v[1] = 4;
        assert!(check(role, 3, format, 1, Some(v)));
        v[2] = 1;
        assert!(!check(role, 3, format, 1, Some(v)));
    }
    for role in [Role::Air, Role::Alpha] {
        let mut v = [0; 10];
        v[0] = 26;
        v[1] = 8;
        v[4] = 16;
        assert!(check(role, 4, 26, 16, Some(v)));
        assert!(!check(role, 3, 26, 16, None));
        v[4] = 8;
        assert!(!check(role, 4, 26, 16, Some(v)));
    }
    assert!(!output_view_valid(Role::Miss, 3, 26, 0, 1080, 1, 1, None));
    assert!(!output_view_valid(Role::Miss, 3, 26, 1920, 1080, 1, 4, None));
}

/// The program's part in this, by its name in the container.
pub(crate) fn role(container: &[u8]) -> Option<Role> {
    let has = |name: &[u8]| container.windows(name.len()).any(|w| w == name);
    if has(b"CS_ScreenProbes_TemporalResolve") {
        Some(Role::Resolve)
    } else if has(b"CS_CacheScreenSpaceRadiance") {
        Some(Role::Radiance)
    } else if has(b"CS_AccumulateLocalLightInscatteringVolume") {
        Some(Role::Air)
    } else if has(b"CS_SpatialFilterAlpha") {
        Some(Role::Alpha)
    } else if is_miss(container) {
        Some(Role::Miss)
    } else {
        None
    }
}

/// `CS_RayMiss_` and the eight hex digits of a variant's hash.
fn is_miss(container: &[u8]) -> bool {
    const NAME: &[u8] = b"CS_RayMiss_";
    container.windows(NAME.len() + 9).any(|w| {
        w.starts_with(NAME) && w[NAME.len()..NAME.len() + 8].iter().all(u8::is_ascii_hexdigit) && w[NAME.len() + 8] == b'_'
    })
}

/// Where the resolve writes the diffuse light (R9G9B9E5 as 32-bit integers)
/// and reads the scene's depth, and where the other writes the light of
/// visible surfaces: root parameter and place in its table, in dwords.
pub(crate) const LIGHT: (u8, u32) = (1, 176);
/// Screen-probe specular GI UAVs written alongside [`LIGHT`] by
/// `CS_ScreenProbes_TemporalResolve_*` (`outSpec2P` R32_UINT, `outSpecP`
/// secondary/skin translucent coat R32_UINT, and `outSpecAlways` R11G11B10).
/// Without RT, missed screen-probe rays inject raw sky radiance (20-60+ HDR)
/// into skin/hair/cloth/window frames through these three buffers.
pub(crate) const SPEC_PACKED: (u8, u32) = (1, 152);
pub(crate) const SPEC_TRANS_PACKED: (u8, u32) = (1, 160);
pub(crate) const SPEC_ALWAYS: (u8, u32) = (1, 192);
pub(crate) const DEPTH: (u8, u32) = (0, 464);
pub(crate) const RADIANCE: (u8, u32) = (1, 16);
/// Where the light the air scatters is.
pub(crate) const AIR: (u8, u32) = (1, 32);
/// Where `CS_SpatialFilterAlpha` writes the light of transparent surfaces and
/// particles (a volume of R11G11B10).
pub(crate) const ALPHA: (u8, u32) = (1, 24);
/// Where the miss program writes the reflected light (R11G11B10, half the
/// picture's size) and where it reads the depth it is given (a 32-bit depth
/// of the picture's size).
pub(crate) const MISS_LIGHT: (u8, u32) = (1, 104);
pub(crate) const MISS_DEPTH: (u8, u32) = (0, 1000);
/// The miss program's first root constant: which surfaces its rays are of.
pub(crate) const MISS_OPAQUE: u32 = 0;
pub(crate) const MISS_ALPHA: u32 = 1;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Set {
    Off,
    Estimate(f32),
    Constant(f32),
}

fn parse(set: &str) -> Set {
    let set = set.trim();
    let number = |t: &str| t.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0);
    match set.strip_prefix("constant:") {
        Some(level) => number(level).map_or(Set::Off, Set::Constant),
        None => number(set).map_or(Set::Off, Set::Estimate),
    }
}

fn set() -> Set {
    static SET: OnceLock<Set> = OnceLock::new();
    *SET.get_or_init(|| {
        if let Ok(val) = std::env::var("LARP_AMBIENT") {
            return parse(&val);
        }
        if !crate::rt::on() {
            tracing::info!(
                "ambient fallback: enabled automatically at 0.72 (once={}, floor={}, alpha={}; set LARP_AMBIENT=0 to disable)",
                u8::from(once()), floor_level(), alpha()
            );
            return Set::Estimate(0.72);
        }
        Set::Off
    })
}

/// Whether the stand-in runs after the title's program of `role`: set, and
/// the title's rays find nothing; or, with them, the band asked for, the
/// estimate on and the program one of the diffuse light's ([`runs`]). With
/// no stand-in set the builder is not asked (asking it can make its
/// pipelines).
pub(crate) fn on(role: Role) -> bool {
    let set = set();
    if set == Set::Off && specular().is_none() {
        return false;
    }
    let builder = crate::rt::on();
    runs(role, true, matches!(set, Set::Estimate(_)), builder, builder && band_now().is_some())
}

/// [`on`] from what it depends on: `any` stand-in set, the diffuse one an
/// `estimate`, the `builder` running, the `band` asked for. Frames where the
/// builder rests count as frames without rays, as for `LARP_AMBIENT`.
fn runs(role: Role, any: bool, estimate: bool, builder: bool, band: bool) -> bool {
    if builder {
        band && estimate && matches!(role, Role::Resolve | Role::Radiance)
    } else {
        any
    }
}

/// With ray tracing (`LARP_AMBIENT_RT=<least>,<most>`; unset: off, the
/// title's own light whenever the builder runs): the diffuse light the
/// title's resolve leaves is kept between `least` and `most` times the
/// estimate, its detail inside the band, its swings and black rooms not.
/// The estimate is `LARP_AMBIENT`'s share (`darner play` sets 0.8): with
/// it unset or a constant, the band does nothing, and says so once.
/// (77137b9's third field, a share of its own, is not taken.)
#[derive(Clone, Copy, PartialEq, Debug)]
struct Band {
    least: f32,
    most: f32,
}

/// What `LARP_AMBIENT_RT` is when only `LARP_AB` names it.
#[cfg(feature = "diagnostics")]
const BAND: Band = Band { least: 0.7, most: 1.5 };

fn parse_band(set: &str) -> Option<Band> {
    let mut parts = set.split(',').map(|p| p.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0));
    let least = parts.next().flatten()?;
    // The top is never under the floor; a missing top is four times, as without rays.
    let most = parts.next().flatten().unwrap_or(4.0).max(least).max(1e-3);
    Some(Band { least, most })
}

fn rt_band() -> Option<Band> {
    static SET: OnceLock<Option<Band>> = OnceLock::new();
    *SET.get_or_init(|| {
        let text = std::env::var("LARP_AMBIENT_RT").ok()?;
        let Some(band) = parse_band(&text) else {
            tracing::warn!(set = %text, "LARP_AMBIENT_RT is not <least>,<most>: no band");
            return None;
        };
        if !matches!(set(), Set::Estimate(_)) {
            tracing::warn!("LARP_AMBIENT_RT needs LARP_AMBIENT=<share> (the estimate): no band");
            return None;
        }
        if text.split(',').count() > 2 {
            tracing::warn!(set = %text, "LARP_AMBIENT_RT: only <least>,<most> are taken");
        }
        tracing::info!(least = band.least, most = band.most, "the stand-in keeps the traced indirect light in a band (LARP_AMBIENT_RT)");
        Some(band)
    })
}

/// The band now: with `LARP_AB` naming `LARP_AMBIENT_RT` (diagnostics
/// builds), on and off while the title runs, at its value or 0.7,1.5.
fn band_now() -> Option<Band> {
    rt_band()
}

/// The multiples of the estimate the title's leftover light is kept
/// between ([`bounds_of`]).
/// `LARP_AMBIENT_HOLD=<share>` (0 to 0.9; unset or 0: off): how much of a
/// point's light comes from the room's slow mean instead of what is on screen
/// now (0.2 without it), with the mean falling four times slower than it
/// rises. For rooms that go dark when their lamp leaves the view (#305).
fn hold() -> f32 {
    static HOLD: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *HOLD.get_or_init(|| {
        let share = match std::env::var("LARP_AMBIENT_HOLD") {
            Ok(v) => v.trim().parse::<f32>().ok().unwrap_or(0.0),
            // As the light of the sky and the room was settled with.
            Err(_) if sky_asked() => 0.65,
            Err(_) if !crate::rt::on() => 0.45,
            Err(_) => 0.0,
        };
        let share = if share.is_finite() { share.clamp(0.0, 0.9) } else { 0.0 };
        if share > 0.0 {
            tracing::info!(share, "the stand-in holds the room's light (LARP_AMBIENT_HOLD)");
        }
        share
    })
}

fn bounds() -> (f32, f32) {
    match band_now() {
        Some(band) => bounds_of(Some(band), crate::rt::on()),
        None => bounds_of(None, false),
    }
}

/// With rays and a band, the band's; else at least the estimate and at most
/// four times it.
fn bounds_of(band: Option<Band>, builder: bool) -> (f32, f32) {
    match band {
        Some(b) if builder => (b.least, b.most),
        _ => (1.0, 4.0),
    }
}

/// `LARP_AMBIENT_SPECULAR=<share>[,<sky>]`: reflections whose rays found
/// nothing take `share` of the estimate along the reflected direction
/// instead of the sky's light; `sky` (0 to 1, 0 if not given) of them stays
/// the title's sky, made no brighter than the estimate. Unset or 0: the
/// title's sky.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Specular {
    share: f32,
    sky: f32,
}

fn parse_specular(set: &str) -> Option<Specular> {
    let mut parts = set.split(',').map(|t| t.trim().parse::<f32>().ok().filter(|v| v.is_finite()));
    let share = parts.next().flatten().filter(|v| *v > 0.0)?;
    let sky = parts.next().flatten().map_or(0.0, |v| v.clamp(0.0, 1.0));
    Some(Specular { share, sky })
}

/// Whether the reflection stand-in is asked for (`LARP_AMBIENT_SPECULAR`): only then does
/// anything follow a dispatch of the miss program.
pub(crate) fn specular_on() -> bool {
    specular().is_some()
}

fn specular() -> Option<Specular> {
    static SET: OnceLock<Option<Specular>> = OnceLock::new();
    *SET.get_or_init(|| {
        if let Ok(val) = std::env::var("LARP_AMBIENT_SPECULAR") {
            return parse_specular(&val);
        }
        if !crate::rt::on() {
            tracing::info!(
                "ambient specular fallback: enabled automatically at 0.75,0.0 (stable depth-free fill=1; set LARP_AMBIENT_SPECULAR=0 to disable)"
            );
            return Some(Specular { share: 0.75, sky: 0.0 });
        }
        None
    })
}

/// `LARP_AMBIENT_ONCE=1`: the estimate is one bounce of the light the
/// title's own lighting put there, not of the stand-in's too.
///
/// The light the visible surfaces send out (the estimate's source) is that of
/// the frame before, which the stand-in had raised: its own light comes back
/// to it, reflected. With a share `level` of what surfaces send out, and
/// surfaces sending out a share `a` of the light they get (`e` their own),
/// the light settles at `level * e / (1 - level * a)` instead of
/// `level * (a * l + e)`: at 0.8 and walls that send out 0.6, 1.9 times
/// one bounce, more near pale surfaces and lamps (the overexposed rooms).
/// With this switch the raise notes, at the 25 places of each cell that the
/// next keep reads, which share of the light there is the title's own; the
/// keep counts each place's light by that share. Light that is the
/// surface's own (lamps) is counted down as well where the stand-in raised
/// it: shortcut, no albedo to tell the two apart.
fn once() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LARP_AMBIENT_ONCE").is_some_and(|v| v == "1"))
}

/// The most the air scatters, as a multiple of the light around
/// (`LARP_AMBIENT_AIR=<multiple>`; unset or 0: what the title has).
fn air() -> f32 {
    static SET: OnceLock<f32> = OnceLock::new();
    *SET.get_or_init(|| {
        if let Ok(set) = std::env::var("LARP_AMBIENT_AIR") {
            return set.trim().parse().ok().filter(|v: &f32| v.is_finite() && *v > 0.0).unwrap_or(0.0);
        }
        if !crate::rt::on() { 1.0 } else { 0.0 }
    })
}

/// The most light transparent surfaces and particles get from their volume,
/// as a multiple of the light around (`LARP_AMBIENT_ALPHA=<multiple>`;
/// unset: 1, on; 0: what the title has; [`Role::Alpha`]).
fn alpha() -> f32 {
    static SET: OnceLock<f32> = OnceLock::new();
    *SET.get_or_init(|| {
        if let Ok(set) = std::env::var("LARP_AMBIENT_ALPHA") {
            return alpha_from(&set);
        }
        if !crate::rt::on() { 0.5 } else { 1.0 }
    })
}

/// [`alpha`] from its setting: a finite multiple over 0, else 0 (off).
fn alpha_from(set: &str) -> f32 {
    set.trim()
        .parse()
        .ok()
        .filter(|v: &f32| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0)
}

/// Opt-in chromatic probe-garbage scrub (`LARP_AMBIENT_CHROMA_SCRUB=1`; off
/// by default): drops acid-green and electric-cyan spikes left by unbuilt or
/// stale screen probes on thin foliage edges while preserving neutral daylight,
/// blue sky, coastal/deep water tones, warm lighting, and natural foliage
/// bounce.
fn chroma_scrub() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| chroma_scrub_for(std::env::var_os("LARP_AMBIENT_CHROMA_SCRUB").as_deref()))
}

fn chroma_scrub_for(env: Option<&std::ffi::OsStr>) -> bool {
    env.is_some_and(|v| v == "1")
}

/// Per-channel cap on screen-probe specular GI UAVs in non-RT mode as a
/// multiple of the local ambient estimate `found`
/// (`LARP_AMBIENT_SPEC_PROBE_CAP`; default `1.0` when RT is off, `0` disables).
fn parse_spec_probe_cap(set: &str) -> f32 {
    let trimmed = set.trim();
    if trimmed.eq_ignore_ascii_case("off") || trimmed.eq_ignore_ascii_case("false") {
        return 0.0;
    }
    trimmed
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0)
        .map_or(0.0, |v| v.min(4.0))
}

fn spec_probe_cap() -> f32 {
    static CAP: OnceLock<f32> = OnceLock::new();
    *CAP.get_or_init(|| {
        if let Ok(val) = std::env::var("LARP_AMBIENT_SPEC_PROBE_CAP") {
            return parse_spec_probe_cap(&val);
        }
        if !crate::rt::on() { 1.0 } else { 0.0 }
    })
}

pub(crate) fn spec_probe_cap_on() -> bool {
    !crate::rt::on() && spec_probe_cap() > 0.0
}

/// Strength and radius of the creases' shade.
fn shade() -> [f32; 2] {
    static SET: OnceLock<[f32; 2]> = OnceLock::new();
    *SET.get_or_init(|| {
        let mut shade = [1.0, 0.6];
        let set = std::env::var("LARP_AMBIENT_SHADE").unwrap_or_default();
        for (to, v) in shade.iter_mut().zip(set.split(',')) {
            if let Ok(v) = v.trim().parse() {
                *to = v;
            }
        }
        shade
    })
}

const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=40, b0), DescriptorTable(SRV(t0, flags=DESCRIPTORS_VOLATILE)), DescriptorTable(UAV(u0)), UAV(u1), UAV(u2)"
#define CX 64
#define CY 36
#define CELLS (CX * CY)
#define PX 160
#define PY 90
cbuffer Set : register(b0) {
    float level; float constant; float strength; float radius;
    float near; float tan_y; uint width; uint height;
    float follow; float most; float air; float once;
    uint chroma_scrub; // 1: the scrub; 2: the sky's light (`sky_open`); from bit 8 the room's light (`RoomLight::word`)
    float least;
    uint hybrid;
    uint frame_lo;
    uint frame_hi; uint camera_valid; float camera_near; float camera_tan;
    float4 camera_right; float4 camera_up; float4 camera_forward; float4 camera_at;
    float camera_far; float camera_aspect; uint no_ray; uint time_ms;
};
Texture2D<float> depth : register(t0);
// Cells: the light they send out (then, at CELLS, the slow mean), from
// CELLS + 1 on where they are, from SHARES on the share of the title's own
// light at each of the 25 places of a cell the keep reads (x; y: written).
#define SHARES (2 * CELLS + 1)
RWStructuredBuffer<float4> cells : register(u1);
// Three a point: red, green and blue, each a mean and a direction.
RWStructuredBuffer<float4> points : register(u2);
#define POINTS_READY (PX * PY * 3)
#define HX 320
#define HY 180
#define TX 80
#define TY 45
#define SNAP_META (SHARES + 25 * CELLS)
#define HIST_META (SNAP_META + 6)
#define SNAP_DEPTH (HIST_META + 6)
#define HIST_DEPTH (SNAP_DEPTH + HX * HY)
#define TRACE (HIST_DEPTH + HX * HY)
#define MEAN_META (TRACE + TX * TY)
#define CLUSTERS (CELLS / 4)
#define CLUSTER_POS (MEAN_META + 4)
#define CLUSTER_LIGHT (CLUSTER_POS + CLUSTERS)

uint2 ready_grid() {
    float2 g = points[POINTS_READY].yz;
    if (all(g == float2(TX, TY))) return uint2(TX, TY);
    if (all(g == float2(64, 36))) return uint2(64, 36);
    if (all(g == float2(48, 27))) return uint2(48, 27);
    return uint2(PX, PY);
}

static const float3 LUMA = float3(0.2126, 0.7152, 0.0722);
// `LARP_AMBIENT_HOLD` (#305): the slow mean's share of a point's light (0:
// the old 0.2), and the mean falls four times slower than it rises, so a lamp
// leaving the view no longer darkens the room at once.
#ifndef HOLD
#define HOLD 0.0
#endif
static const float MEAN_SHARE = HOLD > 0.0 ? HOLD : 0.2;

bool finite1(float v) { return (asuint(v) & 0x7f800000u) != 0x7f800000u; }
bool finite3(float3 v) { return all((asuint(v) & 0x7f800000u) != 0x7f800000u); }
bool finite4(float4 v) { return all((asuint(v) & 0x7f800000u) != 0x7f800000u); }

float3 local_probe(float2 uv, float3 fallback) {
    fallback = finite3(fallback) ? max(fallback, 0.0) : 0.0;
    if (!(points[POINTS_READY].x > 0.0)) return fallback;
    uint2 grid = ready_grid();
    uint2 q = min(uint2(saturate(uv) * float2(grid)), grid - 1);
    uint i = (q.y * grid.x + q.x) * 3;
    float3 probe = float3(points[i].w, points[i + 1].w, points[i + 2].w);
    return finite3(probe) ? max(probe, 0.0) : fallback;
}

float3 cap_luma(float3 value, float ceiling) {
    if (!finite3(value)) return 0.0;
    value = max(value, 0.0);
    float has = dot(value, LUMA);
    return has > max(ceiling, 0.0) ? value * (max(ceiling, 0.0) / has) : value;
}

float3 limit_probe_light(float3 was, float3 found, float ceiling, uint no_ray) {
    was = finite3(was) ? max(was, 0.0) : 0.0;
    if (no_ray != 0) {
        return min(was, max(found, 0.0) * min(ceiling, 1.5));
    }
    float top = max(dot(found, LUMA) * ceiling, 1e-6);
    return was * min(1.0, top / max(dot(was, LUMA), 1e-6));
}

float3 mix_specular(float3 found, float3 sky, float share) {
    found = finite3(found) ? max(found, 0.0) : 0.0;
    sky = finite3(sky) ? max(sky, 0.0) : 0.0;
    sky = min(cap_luma(sky, dot(found, LUMA)), found);
    return lerp(found, sky, saturate(share));
}

// The point seen at a texel, in metres from the eye (x right, y up, z away).
float3 seen(int2 p, float2 size) {
    float d = depth.Load(int3(clamp(p, int2(0, 0), int2(size) - 1), 0));
    if (!finite1(d) || d < 0.0 || d > 1.0) d = 0.0;
    float z = min(near / max(d, 1e-7), 1000.0);
    float2 ndc = (float2(p) + 0.5) / size * 2.0 - 1.0;
    return float3(ndc.x * tan_y * size.x / size.y * z, -ndc.y * tan_y * z, z);
}


float camera_z(float d, float n, float f) {
    return min(n * f / max(n + saturate(d) * (f - n), 1e-6), 1000.0);
}

float3 camera_seen(int2 p) {
    float2 size = float2(width, height);
    p = clamp(p, int2(0, 0), int2(size) - 1);
    float d = depth.Load(int3(p, 0));
    if (!finite1(d) || d < 0.0 || d > 1.0) return float3(0.0, 0.0, 1000.0);
    float z = camera_z(d, camera_near, camera_far);
    float2 uv = (float2(p) + 0.5) / size * 2.0 - 1.0;
    return float3(uv.x * camera_tan * camera_aspect * z, -uv.y * camera_tan * z, z);
}

// The number of the frame is read where a list is recorded, by a thread of the
// title's beside the one that begins frames: passes of frames in a row read it 0,
// 1 or 2 apart (the same as in fsr/history.rs). A 2 is no frame left out, and to
// take it for one threw away the light of the room every few frames, so that it
// was made again of the view alone. The way moved, the turn and the time passed
// are looked at besides.
uint frames_apart(uint lo, uint hi) {
    bool later = frame_hi > hi || (frame_hi == hi && frame_lo >= lo);
    uint2 a = later ? uint2(frame_lo, frame_hi) : uint2(lo, hi);
    uint2 b = later ? uint2(lo, hi) : uint2(frame_lo, frame_hi);
    return a.y - b.y == (a.x < b.x ? 1u : 0u) ? a.x - b.x : 0xffffffffu;
}
bool follows(float4 stamp) { return frames_apart(asuint(stamp.x), asuint(stamp.y)) <= 8u; }
// Two passes of one frame; the camera is compared besides.
bool together(float4 stamp) { return frames_apart(asuint(stamp.x), asuint(stamp.y)) <= 2u; }

bool history_valid() {
    float4 h = cells[HIST_META];
    bool adjacent = follows(h);
    float4 projection = cells[HIST_META + 1];
    return camera_valid != 0 && h.z == 1.0 && adjacent &&
        abs(projection.z - camera_aspect) < 0.02 * camera_aspect &&
        abs(projection.x - camera_tan) < 0.2 * camera_tan &&
        dot(cells[HIST_META + 4].xyz, camera_forward.xyz) > 0.5 &&
        length(cells[HIST_META + 5].xyz - camera_at.xyz) < 15.0;
}

uint2 probe_grid() {
    if (hybrid != 0) return uint2(TX, TY);
#ifdef PERF_PROBES
    if (no_ray != 0) return uint2(PERF_PROBES, PERF_PROBES * 9 / 16);
#endif
    return no_ray != 0 ? uint2(TX, TY) : uint2(PX, PY);
}

float3 stable_miss(float4 room, float4 recent, float share) {
    if (room.a <= 0.0 || recent.a <= 0.0 || !finite3(room.rgb) || !finite3(recent.rgb))
        return 0.0;
    float luma = min(dot(max(room.rgb, 0.0), LUMA), dot(max(recent.rgb, 0.0), LUMA));
    return max(luma, 0.0) * max(share, 0.0);
}

float turn_hold(float previous, float before, float recent, float seconds, float alignment, float moved, bool continuous) {
#ifndef TURN_HOLD
    return 0.0;
#else
    if (!continuous || !finite1(previous) || !finite1(before) || !finite1(recent) ||
        !finite1(seconds) || !finite1(alignment) || !finite1(moved) ||
        moved > 1.25 || alignment < 0.5 || seconds > 0.5) return 0.0;
    float held = max(previous - max(seconds, 0.0) * 0.025, 0.0);
    if (alignment < 0.99995 && recent < before) held = max(held, 0.25 * (before - recent));
    return min(held, 0.04);
#endif
}

float visible_turn_hold() {
    if (camera_valid == 0 || no_ray == 0) return 0.0;
    float4 meta = cells[MEAN_META];
    float4 previous = cells[MEAN_META + 3];
    float seconds = float(time_ms - asuint(meta.w)) * 0.001;
    return turn_hold(previous.w, 0.0, 0.0, seconds,
        dot(previous.xyz, camera_forward.xyz), length(cells[MEAN_META + 1].xyz - camera_at.xyz),
        meta.z == 1.0 && follows(meta));
}

float3 blend_trace(float3 found, float4 traced, float scale) {
    if (!finite4(traced) || traced.w <= 0.0) return found;
    float confidence = saturate(traced.w);
    float3 contribution = min(max(traced.rgb, 0.0) * scale, max(found, 0.0) * confidence);
    return found * (1.0 - 0.5 * confidence) + 0.5 * contribution;
}

#define PACKED_POS (CLUSTER_LIGHT + CLUSTERS)
#define PACKED_LIGHT (PACKED_POS + CELLS)
#define PACKED_COUNT (PACKED_LIGHT + CELLS)
#define WORLD_RGB_META (PACKED_COUNT + 1)
#define WORLD_POS_META (WORLD_RGB_META + 6)
#define WORLD_RGB (WORLD_POS_META + 6)
#define WORLD_POS (WORLD_RGB + CELLS)
#define WORLD_STATE (WORLD_POS + CELLS)
#define WORLD_ANCHORS (WORLD_STATE + 3)
#define WORLD_RESULT (WORLD_ANCHORS + 8)
#define PROBE_DEPTH (WORLD_RESULT + TX * TY)
// `LARP_AMBIENT_SKY` (see `sky_open`): x how far the camera is outdoors (0 to
// 1), y the sky's luminance as last seen, z 1 once written, w spare; then
// where the camera was; then the sky's colour (rgb).
#define SKY_STATE (PROBE_DEPTH + PX * PY)
// `LARP_AMBIENT_ROOM` (`ROOM_LIGHT`, with `SKY`): the light of the room the camera is in,
// w 1 once written ([`steady_room`]).
#define ROOM_STATE (SKY_STATE + 3)
// Its share of the estimate (0: off), the light a cell gives half of, the seconds it takes.
#define ROOM_SHARE (float(chroma_scrub >> 24) / 255.0)
#define ROOM_KNEE (float((chroma_scrub >> 8) & 255u) / 16.0)
#define ROOM_SECONDS (float((chroma_scrub >> 16) & 255u) / 8.0)

// What a cell adds to the room's light. A patch of sun on the floor or a window is
// tens of times the room and in one view, not the next: past the knee it counts for ever
// less. Half its colour: a floor of wood in the sun is not the colour of the whole room.
float3 room_part(float3 rgb) {
    if (!finite3(rgb)) return 0.0;
    rgb = max(rgb, 0.0);
    float luma = dot(rgb, LUMA);
    return lerp(luma.xxx, rgb, 0.5) / (1.0 + luma / max(ROOM_KNEE, 0.05));
}

// How much of the estimate at a surface is the room's own light: none outdoors.
float4 steady_room() {
#ifdef ROOM_LIGHT
    float4 s = cells[SKY_STATE], r = cells[ROOM_STATE];
    if (no_ray != 0 && ROOM_SHARE > 0.0 && s.z == 1.0 && r.w == 1.0 && finite4(s) && finite4(r))
        return float4(max(r.rgb, 0.0), ROOM_SHARE * (1.0 - smoothstep(0.05, 0.5, s.x)));
#endif
    return 0.0;
}

// The share of the sky's light let through, and its luminance. Full from half on, so that
// it does not go up and down with each turn of the view outdoors.
float2 sky_open() {
#ifdef SKY
    float4 s = cells[SKY_STATE];
    if (no_ray != 0 && (chroma_scrub & 2) != 0 && s.z == 1.0 && finite4(s)) return float2(smoothstep(0.05, 0.5, s.x), clamp(s.y, 0.0, 20.0));
#endif
    return 0.0;
}

// The sky's light on a surface facing `n` (view space): the title's own
// diffuse light can be near nothing in the shade, so this does not lean on it.
// All of it facing up, a third facing down.
float3 sky_light(float3 n) {
#ifdef SKY
    float2 sky = sky_open();
    float3 colour = cells[SKY_STATE + 2].rgb;
    if (sky.x <= 0.0 || !finite3(colour)) return 0.0;
    float up = clamp(n.x * camera_right.z + n.y * camera_up.z + n.z * camera_forward.z, -1.0, 1.0);
    return cap_luma(colour, sky.y) * (0.3 * sky.x * lerp(0.33, 1.0, 0.5 + 0.5 * up));
#else
    return 0.0;
#endif
}

float3 to_world(float3 p) {
    return camera_at.xyz + camera_right.xyz*p.x + camera_up.xyz*p.y + camera_forward.xyz*p.z;
}
float3 to_view_vector(float3 p) {
    return float3(dot(p,camera_right.xyz),dot(p,camera_up.xyz),dot(p,camera_forward.xyz));
}
void world_meta(uint idx) {
    cells[idx] = float4(asfloat(frame_lo),asfloat(frame_hi),float(camera_valid),asfloat(time_ms));
    cells[idx+1] = float4(camera_near,camera_tan,camera_aspect,camera_far);
    cells[idx+2] = camera_right;
    cells[idx+3] = camera_up;
    cells[idx+4] = camera_forward;
    cells[idx+5] = camera_at;
}
bool frame_matches(uint idx) {
    float4 v=cells[idx];
    float4 pr=cells[idx+1];
    return camera_valid!=0 && v.z==1 && together(v) &&
        abs(pr.x-camera_near)<max(1e-5,.001*camera_near) && abs(pr.y-camera_tan)<.005*camera_tan &&
        abs(pr.z-camera_aspect)<.005*camera_aspect && abs(pr.w-camera_far)<.005*camera_far && dot(cells[idx+2].xyz,camera_right.xyz)>.9999 &&
        dot(cells[idx+3].xyz,camera_up.xyz)>.9999 && dot(cells[idx+4].xyz,camera_forward.xyz)>.9999 &&
        length(cells[idx+5].xyz-camera_at.xyz)<.05;
}
float world_edge(float3 p) {
    float3 v=to_view_vector(p-camera_at.xyz);
    if (v.z<=0.01) return 4.0;
    return max(abs(v.x)/(v.z*camera_tan*camera_aspect),abs(v.y)/(v.z*camera_tan));
}
bool world_continuous() {
    float4 v=cells[WORLD_STATE];
    return camera_valid!=0 && no_ray!=0 && v.z==1 && follows(v) &&
        time_ms-asuint(v.w)<=500 && length(cells[WORLD_STATE+1].xyz-camera_at.xyz)<2.0 &&
        dot(cells[WORLD_STATE+2].xyz,camera_forward.xyz)>.5;
}
float world_score(float4 pos,float3 rgb) {
    if(pos.w!=1 || !finite3(pos.xyz) || !finite3(rgb)) return 0.0;
    float peak=max(rgb.r,max(rgb.g,rgb.b)), low=min(rgb.r,min(rgb.g,rgb.b));
    return peak>.15 && low<peak*.45 && dot(rgb,LUMA)>.022 ? min(peak-low,4.0) : 0.0;
}
#ifdef WORLD_UPDATE
groupshared float score[64];
groupshared uint picked[64];
[RootSignature(RS)]
[numthreads(64,1,1)]
void world_update(uint tid:SV_GroupIndex) {
    bool match = no_ray!=0 && frame_matches(WORLD_RGB_META) && frame_matches(WORLD_POS_META);
    uint sector=tid/16, lane=tid%16;
    uint best=0;
    float val=0;
    if(match) {
        for(uint j=lane;j<576;j+=16) {
            uint idx=(sector/2*18+j/32)*CX+sector%2*32+j%32;
            float s=world_score(cells[WORLD_POS+idx],cells[WORLD_RGB+idx].rgb);
            if(s>val) {val=s;best=idx;}
        }
    }
    score[tid]=val;picked[tid]=best;
    GroupMemoryBarrierWithGroupSync();
    [unroll]
    for(uint stride=8;stride>0;stride/=2) {
        if(lane<stride && score[tid+stride]>score[tid]) {
            score[tid]=score[tid+stride];picked[tid]=picked[tid+stride];
        }
        GroupMemoryBarrierWithGroupSync();
    }
    if(tid!=0)return;
    bool continuous=world_continuous();
    bool same=asuint(cells[WORLD_STATE].x)==frame_lo && asuint(cells[WORLD_STATE].y)==frame_hi;
    bool already=continuous && same && cells[WORLD_STATE+1].w>0;
    [unroll]
    for(uint a=0;a<4;a++) {
        uint slot=WORLD_ANCHORS+2*a;
        float4 pos=cells[slot], rgb=cells[slot+1];
        if(!continuous || time_ms-asuint(pos.w)>2200 || (match && !already && rgb.w>0 && world_edge(pos.xyz)<.95))
            cells[slot+1]=0;
    }
    if(match && !already) {
        [unroll]
        for(uint q=0;q<4;q++) {
            if(score[q*16]<=0)continue;
            uint idx=picked[q*16];
            float3 pos=cells[WORLD_POS+idx].xyz;
            float3 rgb=cells[WORLD_RGB+idx].rgb;
            uint chosen=4,empty=4;
            [unroll]
            for(uint a=0;a<4;a++) {
                uint slot=WORLD_ANCHORS+2*a;
                if(cells[slot+1].w<=0)empty=a;
                else if(length(cells[slot].xyz-pos)<.75)chosen=a;
            }
            if(chosen==4)chosen=empty;
            if(chosen==4)continue;
            uint slot=WORLD_ANCHORS+2*chosen;
            cells[slot]=float4(pos,asfloat(time_ms));
            cells[slot+1]=float4(min(rgb,3.0),1.0);
        }
    }
    cells[WORLD_STATE]=float4(asfloat(frame_lo),asfloat(frame_hi),float(camera_valid!=0 && no_ray!=0),asfloat(time_ms));
    cells[WORLD_STATE+1]=float4(camera_at.xyz,match||already?1:0);
    cells[WORLD_STATE+2]=camera_forward;
}
#endif
#ifdef WORLD_REFLECT
[RootSignature(RS)]
[numthreads(8,8,1)]
void world_reflect(uint3 at:SV_DispatchThreadID) {
    if(at.x>=TX || at.y>=TY)return;
    uint idx=WORLD_RESULT+at.y*TX+at.x;
    cells[idx]=0;
    if(!world_continuous())return;
    int2 p=int2((float2(at.xy)+.5)*float2(width,height)/float2(TX,TY));
    float3 c=camera_seen(p);
    if(c.z<.15||c.z>60)return;
    float3 l=camera_seen(p+int2(-1,0)),r=camera_seen(p+int2(1,0));
    float3 u=camera_seen(p+int2(0,-1)),d=camera_seen(p+int2(0,1));
    float3 dx=abs(l.z-c.z)<abs(r.z-c.z)?c-l:r-c;
    float3 dy=abs(u.z-c.z)<abs(d.z-c.z)?c-u:d-c;
    if(max(abs(dx.z),abs(dy.z))>max(.04,.04*c.z))return;
    float3 n=cross(dy,dx);
    if(!finite3(n)||dot(n,n)<1e-16)return;
    n=normalize(n);
    float3 pos=to_world(c), ray=reflect(normalize(c),n);
    float3 result=0;
    [unroll]
    for(uint a=0;a<4;a++) {
        float4 proxy=cells[WORLD_ANCHORS+2*a], rgb=cells[WORLD_ANCHORS+2*a+1];
        float age=float(time_ms-asuint(proxy.w))*.001;
        if(rgb.w<=0 || age>2.2)continue;
        float3 delta=to_view_vector(proxy.xyz-pos);
        float dist=dot(delta,delta);
        if(dist<.04||dist>900)continue;
        float alignment=saturate(dot(delta*rsqrt(dist),ray));
        float off=smoothstep(.92,1.12,world_edge(proxy.xyz));
        float fade=1.0-smoothstep(1.3,2.2,age);
        float strength=pow(alignment,64.0)*off*fade*.22;
        result=max(result,min(rgb.rgb*strength,0.60));
    }
    cells[idx]=float4(cap_luma(result,.18),c.z);
}
#endif

#ifdef SNAPSHOT
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void snapshot(uint3 id : SV_DispatchThreadID) {
    if (id.x >= HX || id.y >= HY) return;
    if (id.x == 0 && id.y == 0) {
        cells[SNAP_META] = float4(asfloat(frame_lo), asfloat(frame_hi), float(camera_valid), camera_near);
        cells[SNAP_META + 1] = float4(camera_tan, camera_far, camera_aspect, 0);
        cells[SNAP_META + 2] = camera_right;
        cells[SNAP_META + 3] = camera_up;
        cells[SNAP_META + 4] = camera_forward;
        cells[SNAP_META + 5] = camera_at;
    }
    if (camera_valid == 0) return;
    int2 p = int2((float2(id.xy) + 0.5) / float2(HX, HY) * float2(width, height));
    float z = camera_seen(p).z;
    cells[SNAP_DEPTH + id.y * HX + id.x] = float4(z, 0, 0, 0);
}
#endif

#ifdef LINK_HISTORY
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void link_history(uint3 id : SV_DispatchThreadID) {
    if (id.x >= HX || id.y >= HY) return;
    float4 saved = cells[SNAP_META];
    float4 proj = cells[SNAP_META + 1];
    bool valid = camera_valid != 0 && saved.z == 1.0 &&
        together(saved) &&
        abs(saved.w - camera_near) < 1e-4 &&
        all(abs(proj.xyz - float3(camera_tan, camera_far, camera_aspect)) < 1e-3) &&
        all(abs(cells[SNAP_META + 2].xyz - camera_right.xyz) < 1e-4) &&
        all(abs(cells[SNAP_META + 3].xyz - camera_up.xyz) < 1e-4) &&
        all(abs(cells[SNAP_META + 4].xyz - camera_forward.xyz) < 1e-4) &&
        all(abs(cells[SNAP_META + 5].xyz - camera_at.xyz) < 1e-3);
    if (id.x == 0 && id.y == 0) {
        cells[HIST_META] = float4(saved.xy, valid ? 1.0 : 0.0, saved.w);
        for (uint i = 1; i < 6; ++i) cells[HIST_META + i] = cells[SNAP_META + i];
    }
    if (valid) cells[HIST_DEPTH + id.y * HX + id.x] = cells[SNAP_DEPTH + id.y * HX + id.x];
}
#endif

#ifdef TRACE_DIFFUSE
float3 camera_normal(int2 p, float3 c) {
    float3 l = camera_seen(p + int2(-1, 0));
    float3 r = camera_seen(p + int2(1, 0));
    float3 u = camera_seen(p + int2(0, -1));
    float3 d = camera_seen(p + int2(0, 1));
    float3 dx = abs(l.z - c.z) < abs(r.z - c.z) ? c - l : r - c;
    float3 dy = abs(u.z - c.z) < abs(d.z - c.z) ? c - u : d - c;
    float3 n = normalize(cross(dy, dx) + float3(0, 0, -1e-9));
    return dot(n, c) > 0.0 ? -n : n;
}

float4 trace_hit(float3 origin, float3 ray, float first,
                 float3 old_right, float3 old_up, float3 old_forward, float3 old_at,
                 float2 old_projection) {
    float prev_gap = -1e4;
    float t = first;
    [loop]
    for (uint k = 0; k < 20; ++k) {
        float3 q = origin + ray * t;
        if (q.z <= 0.01 || t >= 20.0) break;
        float2 uv = float2(q.x / (q.z * camera_tan * camera_aspect),
                          -q.y / (q.z * camera_tan)) * 0.5 + 0.5;
        if (any(uv < 0.0) || any(uv >= 1.0)) break;
        int2 texel = min(int2(uv * float2(width, height)), int2(width, height) - 1);
        float3 surface = camera_seen(texel);
        float gap = q.z - surface.z;
        float bias = 0.025 + 0.008 * q.z;
        float thickness = 0.10 + 0.025 * q.z;
        if (k > 0 && surface.z < 400.0 && prev_gap < -bias && gap >= -bias && gap < thickness) {
            float3 world = camera_at.xyz + surface.x * camera_right.xyz +
                           surface.y * camera_up.xyz + surface.z * camera_forward.xyz - old_at;
            float3 old = float3(dot(world, old_right), dot(world, old_up), dot(world, old_forward));
            if (old.z <= 0.01 || !finite3(old)) return 0;
            float2 old_uv = float2(old.x / (old.z * old_projection.x * old_projection.y),
                                  -old.y / (old.z * old_projection.x)) * 0.5 + 0.5;
            if (any(old_uv < 0.0) || any(old_uv >= 1.0)) return 0;
            uint2 old_texel = min(uint2(old_uv * float2(HX, HY)), uint2(HX-1, HY-1));
            float old_z = cells[HIST_DEPTH + old_texel.y * HX + old_texel.x].x;
            if (!finite1(old_z) || old_z <= 0 || old_z >= 1000 ||
                abs(old_z - old.z) >= 0.05 + 0.035 * old.z) return 0;
            uint2 cell = min(uint2(old_uv * float2(CX, CY)), uint2(CX-1, CY-1));
            float3 rgb = cells[cell.y * CX + cell.x].rgb;
            if (!finite3(rgb)) return 0;
            return float4(max(rgb, 0.0), 1.0);
        }
        if (gap > thickness) break;
        prev_gap = gap;
        t *= 1.35;
    }
    return 0;
}

[RootSignature(RS)]
[numthreads(8, 8, 1)]
void trace_diffuse(uint3 id : SV_DispatchThreadID) {
    if (id.x >= TX || id.y >= TY) return;
    uint at = TRACE + id.y * TX + id.x;
    if (!history_valid() || cells[CELLS].a == 0.0) {
        cells[at] = 0;
        return;
    }
    int2 p = int2((float2(id.xy) + 0.5) / float2(TX, TY) * float2(width, height));
    float3 c = camera_seen(p);
    if (c.z >= 400.0 || !finite3(c)) {
        cells[at] = 0;
        return;
    }
    float3 n = camera_normal(p, c);
    if (!finite3(n)) {
        cells[at] = 0;
        return;
    }
    float3 axis = abs(n.y) > 0.9 ? float3(1, 0, 0) : float3(0, 1, 0);
    float3 tangent = normalize(cross(axis, n));
    float3 bitangent = cross(n, tangent);
    float3 origin = c + n * max(0.025, 0.006 * c.z);
    float3 old_right = cells[HIST_META + 2].xyz;
    float3 old_up = cells[HIST_META + 3].xyz;
    float3 old_forward = cells[HIST_META + 4].xyz;
    float3 old_at = cells[HIST_META + 5].xyz;
    float2 old_projection = cells[HIST_META + 1].xz;
    float4 sum = 0;
    [loop]
    for (uint i = 0; i < 24; ++i) {
        float rr = (float(i) + 0.5) / 24.0;
        float si, co;
        sincos(float(i) * 2.399963, si, co);
        float3 ray = sqrt(rr) * (co * tangent + si * bitangent) + sqrt(1.0 - rr) * n;
        sum += trace_hit(origin, ray, max(0.05, 0.015 * c.z),
                         old_right, old_up, old_forward, old_at, old_projection);
    }
    cells[at] = sum / 24.0;
}
#endif

#ifdef KEEP
RWTexture2D<float3> radiance : register(u0);
[RootSignature(RS)]
[numthreads(8, 4, 1)]
void keep(uint3 at : SV_DispatchThreadID) {
    uint w, h;
    radiance.GetDimensions(w, h);
    float3 sum = 0;
    for (uint y = 0; y < 5; y++) for (uint x = 0; x < 5; x++) {
        uint2 p = uint2((float2(at.xy) + (float2(x, y) + 0.5) / 5.0) * float2(w, h) / float2(CX, CY));
        float3 c = max(radiance[p], 0.0);
        c = any(isnan(c)) || any(isinf(c)) ? 0.0 : c;
        // Lamps and glints count, but not for everything.
        c /= max(1.0, dot(c, LUMA) / 20.0);
        // Not the stand-in's own light, reflected (`once`).
        float4 share = cells[SHARES + (at.y * CX + at.x) * 25 + y * 5 + x];
        sum += once > 0.0 && share.y > 0.0 ? c * saturate(share.x) : c;
#ifdef WORLD_CACHE
        if (x==2 && y==2 && camera_valid!=0 && no_ray!=0) cells[WORLD_RGB+at.y*CX+at.x]=float4(c,1);
#endif
    }
    cells[at.y * CX + at.x] = float4(sum / 25.0, 1.0);
#ifdef WORLD_CACHE
    if(at.x==0&&at.y==0)world_meta(WORLD_RGB_META);
#endif
}
groupshared float3 sh_mean[64];
#ifdef SKY
// Above the horizon: how many cells, how many of them sky, how many sky or
// farther than a room goes; anywhere, how many far off (the sea, a field).
// Then the sky's colour and its weight.
#ifdef ROOM_LIGHT
groupshared float3 sh_room[64];
#endif
groupshared float4 sh_sky[64];
groupshared float4 sh_blue[64];
// How many cells hold a light no lit room has, ground in full sun, and that light.
groupshared float2 sh_sun[64];
float2 sky_next(float2 was, bool known, float above, float open, float far_off, float wide, float sun, float ground, float light, float seconds, float moved) {
    seconds = clamp(seconds, 0.0, 0.5);
    if (above >= 0.06) {
        // Under trees little sky shows, but what is up there is far; a room's
        // window shows sky among near walls.
        float target = smoothstep(0.003, 0.02, open) * smoothstep(0.22, 0.5, far_off);
        if (!known) return float2(target, light);
        // What was known outdoors only goes where the view is a room's: next to
        // nothing far above the horizon. Between posts, walls and trees it holds.
        float room = 1.0 - smoothstep(0.03, 0.2, far_off);
        float rate = target > was.x ? 1.0 - exp(-seconds / 0.8) : 1.0 - exp(-(seconds / 10.0 + moved / 5.0) * room);
        // The sky's own light is only learnt from a view with enough of it; while
        // nothing is known of it, any piece of sky (between leaves) will do.
        if (was.y <= 0.0) return float2(lerp(was.x, target, rate), light);
        // Slowly: the sky is not as bright all around, and the light on the ground
        // must not follow where one looks.
        float level = open >= 0.03 ? lerp(was.y, light, 1.0 - exp(-seconds / 8.0)) : was.y;
        return float2(lerp(was.x, target, rate), level);
    }
    if (!known) return 0.0;
    // Looking down says little of the sky, but a good part of the view far off is no
    // room's: one who leaves a house looking down has not seen the sky yet.
    // Nor is a good part of it in full sun: straight down there is nothing far off.
    // The patch a window throws on a floor is smaller.
    float lit = smoothstep(0.25, 0.45, sun);
    float outside = max(smoothstep(0.10, 0.22, wide), lit);
    float rise = 1.0 - exp(-seconds / 0.8);
    // The sky learnt through a window is far too dark a one (22 Dec: 0.10 for 1.3, the
    // shade black): over ground in full sun it has a tenth of that ground's light at least.
    float level = max(was.y, lerp(was.y, 0.1 * ground, rise * lit));
    if (outside > was.x) return float2(lerp(was.x, outside, rise), level);
    // Else what was known fades with the way walked.
    return float2(was.x * exp(-moved / 60.0), level);
}
#endif
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void mean(uint tid : SV_GroupIndex) {
    float3 acc = 0;
    for (uint i = tid; i < CELLS; i += 64) acc += cells[i].rgb;
    sh_mean[tid] = acc;
#ifdef ROOM_LIGHT
    float3 part = 0;
    for (uint r = tid; r < CELLS; r += 64) part += room_part(cells[r].rgb);
    sh_room[tid] = part;
#endif
#ifdef SKY
    float4 seen_sky = 0;
    float4 seen_blue = 0;
    float2 seen_sun = 0;
    if (camera_valid != 0 && no_ray != 0) {
        for (uint j = tid; j < CELLS; j += 64) {
            // Placed by the frame before; the world's z is up.
            float3 v = cells[CELLS + 1 + j].xyz;
            float len = length(v);
            if (!finite1(len) || len < 0.05) continue;
            float up = (v.x * camera_right.z + v.y * camera_up.z + v.z * camera_forward.z) / len;
            seen_sky.w += v.z >= 25.0 ? 1.0 : 0.0;
            float3 rgb = cells[j].rgb;
            if (finite3(rgb) && dot(rgb, LUMA) >= 1.5) seen_sun += float2(1.0, dot(rgb, LUMA));
            if (up < 0.05) continue;
            bool sky = v.z >= 999.0;
            seen_sky.xyz += float3(1.0, sky ? 1.0 : 0.0, v.z >= 12.0 ? 1.0 : 0.0);
            if (sky && finite3(rgb)) {
                // The sun must not stand for the whole sky.
                rgb = max(rgb, 0.0);
                float w = 1.0 / (1.0 + dot(rgb, LUMA));
                seen_blue += float4(rgb * w, w);
            }
        }
    }
    sh_sky[tid] = seen_sky;
    sh_blue[tid] = seen_blue;
    sh_sun[tid] = seen_sun;
#endif
    GroupMemoryBarrierWithGroupSync();
    [unroll]
    for (uint stride = 32; stride > 0; stride >>= 1) {
        if (tid < stride) sh_mean[tid] += sh_mean[tid + stride];
#ifdef SKY
        if (tid < stride) {
            sh_sky[tid] += sh_sky[tid + stride];
            sh_blue[tid] += sh_blue[tid + stride];
            sh_sun[tid] += sh_sun[tid + stride];
#ifdef ROOM_LIGHT
            sh_room[tid] += sh_room[tid + stride];
#endif
        }
#endif
        GroupMemoryBarrierWithGroupSync();
    }
    if (tid == 0) {
        float4 was = cells[CELLS];
        float3 now = sh_mean[0] / CELLS;
        float4 recent = cells[MEAN_META + 2];
        cells[MEAN_META + 2] = float4(now, 1.0);
        float4 meta = cells[MEAN_META];
        uint old_lo = asuint(meta.x), old_hi = asuint(meta.y);
        bool same = frame_lo == old_lo && frame_hi == old_hi;
        bool adjacent = !same && follows(meta);
        bool cut = camera_valid != 0 && meta.z == 1.0 && !same &&
            (!adjacent || length(cells[MEAN_META + 1].xyz - camera_at.xyz) >= 15.0);
        float rate = HOLD > 0.0 && dot(now, LUMA) < dot(was.rgb, LUMA) ? follow * 0.25 : follow;
        cells[CELLS] = float4(was.a > 0.0 && !cut ? lerp(was.rgb, now, rate) : now, 1.0);
        if (cut) points[POINTS_READY] = 0;
        if (camera_valid == 0 || no_ray == 0) cells[MEAN_META + 3] = 0.0;
#ifdef SKY
        if (camera_valid == 0 || no_ray == 0) {
            cells[SKY_STATE] = 0;
#ifdef ROOM_LIGHT
            cells[ROOM_STATE] = 0;
#endif
        } else if (!same || meta.z == 0.0) {
            float4 state = cells[SKY_STATE];
            bool known = state.z == 1.0 && finite4(state);
            // A frame left out is no other place: what is known fades with the way
            // moved, which a jump elsewhere is as well.
            float4 got = sh_sky[0];
            float3 blue = sh_blue[0].rgb / max(sh_blue[0].w, 1e-6);
            float open = got.y / max(got.x, 1.0);
            float3 hue = cells[SKY_STATE + 2].rgb;
            float2 next = sky_next(state.xy, known, got.x / CELLS, open,
                got.z / max(got.x, 1.0), got.w / CELLS, sh_sun[0].x / CELLS, sh_sun[0].y / max(sh_sun[0].x, 1.0), dot(blue, LUMA), float(time_ms - asuint(meta.w)) * 0.001,
                known ? length(cells[SKY_STATE + 1].xyz - camera_at.xyz) : 0.0);
            // Kept for the log: far off above the horizon plus, by tens, anywhere (percent)
            // and, by ten thousands, in full sun (percent).
            cells[SKY_STATE] = float4(next, 1.0, got.z / max(got.x, 1.0) + 10.0 * floor(100.0 * got.w / CELLS)
                + 10000.0 * floor(100.0 * sh_sun[0].x / CELLS));
            cells[SKY_STATE + 1] = camera_at;
            bool learnt = finite3(hue) && dot(hue, LUMA) > 0.0;
            if (open >= 0.03 || (!learnt && open > 0.0)) {
                float ease = known && learnt && finite3(hue) ? 1.0 - exp(-clamp(float(time_ms - asuint(meta.w)) * 0.001, 0.0, 0.5) / 8.0) : 1.0;
                hue = lerp(known && learnt ? hue : blue, blue, ease);
            } else if (!known) {
                hue = 0.0;
            }
            cells[SKY_STATE + 2] = float4(hue, open);
#ifdef ROOM_LIGHT
            // Slowly, so that it is the room's and not the view's; the light of the
            // outdoors is let go faster by one who comes in.
            float4 held_room = cells[ROOM_STATE];
            float3 seen_room = sh_room[0] / CELLS;
            float room_ease = 1.0 - exp(-clamp(float(time_ms - asuint(meta.w)) * 0.001, 0.0, 0.5) / lerp(max(ROOM_SECONDS, 0.1), 2.0, saturate(next.x)));
            cells[ROOM_STATE] = float4(held_room.w == 1.0 && finite4(held_room) && !cut ? lerp(held_room.rgb, seen_room, room_ease) : seen_room, 1.0);
#endif
        }
#endif
        if (!same || meta.z == 0.0) {
            float4 previous = cells[MEAN_META + 3];
            float seconds = float(time_ms - asuint(meta.w)) * 0.001;
            float held = turn_hold(previous.w, dot(max(recent.rgb, 0.0), LUMA),
                dot(max(now, 0.0), LUMA), seconds, dot(previous.xyz, camera_forward.xyz),
                length(cells[MEAN_META + 1].xyz - camera_at.xyz),
                no_ray != 0 && camera_valid != 0 && meta.z == 1.0 && adjacent && recent.a > 0.0 && !cut);
            cells[MEAN_META + 3] = float4(camera_forward.xyz, held);
            cells[MEAN_META] = float4(asfloat(frame_lo), asfloat(frame_hi), float(camera_valid), asfloat(time_ms));
#ifdef TURN_DIFFUSE
            // Store only uncorrected radiance history. Never feed the raised output back.
            float4 origin = cells[MEAN_META + 1];
            float travel = length(origin.xyz - camera_at.xyz);
            float anchor = 0.0;
            if (held > 0.0 && finite1(travel) && finite1(origin.w) && finite4(was) && was.a > 0.0) {
                float loss = max(dot(was.rgb - now, LUMA), 0.0);
                anchor = min(0.08, max(origin.w * exp2(-seconds / 5.0 - travel), loss * 0.25));
            } else if (adjacent && !cut && camera_valid != 0 && no_ray != 0 && meta.z == 1.0 &&
                       seconds <= 0.5 && travel < 1.25 && finite1(origin.w) &&
                       dot(previous.xyz, camera_forward.xyz) >= 0.5) {
                anchor = clamp(origin.w, 0.0, 0.08) * exp2(-seconds / 5.0 - travel);
            }
            cells[MEAN_META + 1] = float4(camera_at.xyz, anchor);
#else
            cells[MEAN_META + 1] = camera_at;
#endif
        }
    }
}
#endif

#ifdef PLACE
#ifdef COHERENT_GATHER
groupshared float4 tile_pos[32];
groupshared float3 tile_rgb[32];
#endif
[RootSignature(RS)]
[numthreads(8, 4, 1)]
void place(uint3 at : SV_DispatchThreadID, uint tid : SV_GroupIndex) {
    float2 size = float2(width, height);
    float3 p = seen(int2((float2(at.xy) + 0.5) * size / float2(CX, CY)), size);
    uint index = at.y * CX + at.x;
    float4 position = float4(p, p.z * p.z);
    cells[CELLS + 1 + index] = position;
#ifdef WORLD_CACHE
    if (camera_valid!=0 && no_ray!=0) {
        float3 v=camera_seen(int2((float2(at.xy)+.5)*size/float2(CX,CY)));
        cells[WORLD_POS+index]=float4(to_world(v),v.z>.15&&v.z<40?1:0);
    }
    if(at.x==0&&at.y==0)world_meta(WORLD_POS_META);
#endif
#ifdef COHERENT_GATHER
    tile_pos[tid] = position;
    tile_rgb[tid] = cells[index].rgb;
    GroupMemoryBarrierWithGroupSync();
    if ((at.x & 1u) == 0 && (at.y & 1u) == 0) {
        float4 p0 = tile_pos[tid], p1 = tile_pos[tid+1], p2 = tile_pos[tid+8], p3 = tile_pos[tid+9];
        float3 l0 = tile_rgb[tid], l1 = tile_rgb[tid+1], l2 = tile_rgb[tid+8], l3 = tile_rgb[tid+9];
        float weight = p0.w+p1.w+p2.w+p3.w;
        float3 center = (p0.xyz*p0.w+p1.xyz*p1.w+p2.xyz*p2.w+p3.xyz*p3.w)/max(weight,1e-6);
        float3 color = (l0*p0.w+l1*p1.w+l2*p2.w+l3*p3.w)/max(weight,1e-6);
        float tolerance = 0.025*center.z;
        float spread = max(max(length(p0.xyz-center),length(p1.xyz-center)),max(length(p2.xyz-center),length(p3.xyz-center)));
        float3 error = max(max(abs(l0-color),abs(l1-color)),max(abs(l2-color),abs(l3-color)));
        bool coherent = finite3(center) && finite3(color) && finite1(weight) && center.z < 200 &&
            spread <= tolerance && all(error <= max(0.0015,0.05*color));
        uint group_index = (at.y/2)*(CX/2)+at.x/2;
        cells[CLUSTER_POS+group_index] = float4(center,weight);
        cells[CLUSTER_LIGHT+group_index] = float4(color,coherent ? 1.0 : 0.0);
    }
#endif
}
#endif

#ifdef COMPACT_CELLS
groupshared uint offsets[64];
[RootSignature(RS)]
[numthreads(64,1,1)]
void compact_cells(uint tid:SV_GroupIndex) {
    uint count=0;
    [unroll]
    for(uint j=0;j<9;j++) count+=cells[CLUSTER_LIGHT+tid*9+j].w>0?1:4;
    offsets[tid]=count;
    GroupMemoryBarrierWithGroupSync();
    [unroll]
    for(uint stride=1;stride<64;stride*=2) {
        uint extra=0;
        if(tid>=stride)extra=offsets[tid-stride];
        GroupMemoryBarrierWithGroupSync();
        offsets[tid]+=extra;
        GroupMemoryBarrierWithGroupSync();
    }
    uint out_index=offsets[tid]-count;
    if(tid==63)cells[PACKED_COUNT]=float4(float(offsets[tid]),0,0,0);
    [unroll]
    for(uint j=0;j<9;j++) {
        uint idx=tid*9+j;
        float4 color=cells[CLUSTER_LIGHT+idx];
        if(color.w>0) {
            cells[PACKED_POS+out_index]=cells[CLUSTER_POS+idx];
            cells[PACKED_LIGHT+out_index]=float4(color.rgb,0);
            out_index++;
        } else {
            uint first=(idx/(CX/2))*2*CX+(idx%(CX/2))*2;
            [unroll]
            for(uint k=0;k<4;k++) {
                uint cell=first+(k/2)*CX+k%2;
                cells[PACKED_POS+out_index]=cells[CELLS+1+cell];
                cells[PACKED_LIGHT+out_index]=cells[cell];
                out_index++;
            }
        }
    }
}
#endif
#ifdef GATHER
groupshared float4 sh_cpos[128];
groupshared float3 sh_clight[128];
[RootSignature(RS)]
[numthreads(16, 8, 1)]
void gather(uint3 at : SV_DispatchThreadID, uint tid : SV_GroupIndex) {
    // The CPU can record a keep ahead of a gather that executes first.
    uint2 grid = probe_grid();
    bool valid = (cells[CELLS].a != 0.0) && (at.x < grid.x && at.y < grid.y);
    float2 size = float2(width, height);
    float3 p = valid ? seen(int2((float2(at.xy) + 0.5) * size / float2(grid)), size) : float3(0, 0, 1);
    float r2 = 0.25 + 0.0025 * p.z * p.z;
    float whole = 0;
    float3 toward = 0, light = 0, red = 0, green = 0, blue = 0;
#ifdef COHERENT_GATHER
    uint count=clamp(uint(cells[PACKED_COUNT].x),1u,CELLS);
#else
    uint count=CELLS;
#endif
    for (uint tile = 0; tile < CELLS; tile += 128) {
        uint idx = tile + tid;
#ifdef COHERENT_GATHER
        if(idx<count) {
            sh_cpos[tid]=cells[PACKED_POS+idx];
            sh_clight[tid]=cells[PACKED_LIGHT+idx].rgb;
        }
#else
        sh_cpos[tid] = cells[CELLS + 1 + idx];
        sh_clight[tid] = cells[idx].rgb;
#endif
        GroupMemoryBarrierWithGroupSync();
        if (valid && tile<count) {
            for (uint k = 0; k < min(128u,count-tile); k++) {
                float4 c=sh_cpos[k];
                float3 L=sh_clight[k];
                float3 d = c.xyz - p;
                float dd = dot(d, d);
                float w = c.w * rcp(dd + r2);
                float3 dir = d * rsqrt(dd + 0.25 * r2);
                whole += w;
                float3 moment = w * dir;
                toward += moment;
                light += w * L;
                red += L.r * moment;
                green += L.g * moment;
                blue += L.b * moment;
            }
        }
        GroupMemoryBarrierWithGroupSync();
    }
    if (!valid) {
        if (at.x == 0 && at.y == 0) points[POINTS_READY] = 0;
        return;
    }
    whole = max(whole, 1e-6);
    float inv_whole = rcp(whole);
    light *= inv_whole;
    toward *= inv_whole;
    uint at0 = (at.y * grid.x + at.x) * 3;
#ifdef PROBE_Z_CACHE
    cells[PROBE_DEPTH + at0/3] = float4(p.z,0,0,0);
#endif
    points[at0] = float4(red * inv_whole - light.r * toward, light.r);
    points[at0 + 1] = float4(green * inv_whole - light.g * toward, light.g);
    points[at0 + 2] = float4(blue * inv_whole - light.b * toward, light.b);
    // The UAV barrier after this dispatch makes the points and flag visible together.
    if (at0 == 0) points[POINTS_READY] = float4(1, float2(grid), visible_turn_hold());
}
#endif

#ifdef AIR
RWTexture3D<float3> scattered : register(u0);
// No more than a multiple of the light around: of the room as the last
// seconds showed it, and of the surface seen in this direction (towards a
// window the air outside may be as bright as the sky is). With AIR_ROOM
// (`LARP_AMBIENT_AIR_ROOM=1`, [`air_room_asked`]) the near air is held to the
// lesser of the room's light and the surface's in that direction, so a room
// mean raised by a menu, a lamp or the outdoors before cannot fill a dark
// interior with a milky veil (old GitHub #1395).
[RootSignature(RS)]
[numthreads(8, 8, 2)]
void clear_air(uint3 at : SV_DispatchThreadID) {
    uint w, h, d;
    scattered.GetDimensions(w, h, d);
    if (at.x >= w || at.y >= h || at.z >= d) return;
    float4 room = cells[CELLS];
    if (room.a == 0.0) return;
    float3 seen_there = local_probe((float2(at.xy) + 0.5) / float2(w, h), room.rgb);
    float far = float(at.z) / float(d);
#ifdef AIR_ROOM
    float seen_luma = max(dot(seen_there, LUMA), 0.0);
    float room_luma = min(max(dot(room.rgb, LUMA), 0.0), seen_luma);
    float cap = air * lerp(room_luma, seen_luma, far);
#else
    float cap = air * lerp(dot(room.rgb, LUMA), dot(seen_there, LUMA), far);
#endif
    float3 c = scattered[at];
    float has = dot(c, LUMA);
    if (has > cap) scattered[at] = c * (cap / has);
}
#endif

#ifdef REFLECT
RWTexture2D<float3> reflected : register(u0);
// Each texel of the reflections' image (half the picture's size): the light
// the points around send along the reflected direction, as `raise` takes it
// along the normal; `level` is the share, `constant` the share of the
// title's sky kept, made no brighter than that.
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void reflect_light(uint3 at : SV_DispatchThreadID) {
    uint w, h;
    reflected.GetDimensions(w, h);
    if (at.x >= w || at.y >= h) return;
    if (cells[CELLS].a == 0.0 || points[POINTS_READY].x == 0.0) return;
    float2 size = float2(width, height);
    int2 p = int2((float2(at.xy) + 0.5) * size / float2(w, h));
    float3 c = seen(p, size);
    // Nothing is reflected by the sky.
    if (c.z >= 999.0) return;
    float3 l = seen(p + int2(-1, 0), size), r = seen(p + int2(1, 0), size);
    float3 u = seen(p + int2(0, -1), size), d = seen(p + int2(0, 1), size);
    float3 dx = abs(l.z - c.z) < abs(r.z - c.z) ? c - l : r - c;
    float3 dy = abs(u.z - c.z) < abs(d.z - c.z) ? c - u : d - c;
    float3 normal = cross(dy, dx);
    if (!finite3(normal) || dot(normal, normal) <= 1e-16) return;
    float3 n = normalize(normal);
    if (dot(n, c) > 0.0) n = -n;
    float3 v = normalize(c);
    float3 ray = v - 2.0 * dot(v, n) * n;
    uint2 grid = ready_grid();
    float2 g = (float2(p) + 0.5) / size * float2(grid) - 0.5;
    int2 g0 = int2(floor(g));
    float2 f = g - float2(g0);
    float4 sr = 0, sg = 0, sb = 0;
    float sum = 0;
    for (int k = 0; k < 4; k++) {
        int2 q = clamp(g0 + int2(k & 1, k >> 1), int2(0, 0), int2(grid) - 1);
        float z = seen(int2((float2(q) + 0.5) * size / float2(grid)), size).z;
        float2 b = float2(k & 1 ? f.x : 1 - f.x, k >> 1 ? f.y : 1 - f.y);
        float wgt = (b.x * b.y + 1e-3) / (0.02 + abs(z - c.z) / c.z);
        uint at0 = (q.y * grid.x + q.x) * 3;
        sr += wgt * points[at0];
        sg += wgt * points[at0 + 1];
        sb += wgt * points[at0 + 2];
        sum += wgt;
    }
    float3 all = float3(sr.w, sg.w, sb.w) / sum;
    // Radiance from the first moments: three times the direction's share
    // for an even spread of directions, a little less for a smooth image.
    float3 found = all + 2.0 * float3(dot(sr.xyz, ray), dot(sg.xyz, ray), dot(sb.xyz, ray)) / sum;
    found = clamp(found, 0.1 * all, 3.0 * all);
    found = lerp(found, cells[CELLS].rgb, MEAN_SHARE) * level;
    found = any(isnan(found)) || any(isinf(found)) ? 0.0 : max(found, 0.0);
    reflected[at.xy] = mix_specular(found, reflected[at.xy], constant);
}
#endif

#ifdef BOUND
RWTexture2D<float3> reflected : register(u0);
groupshared float bound_held;
// The same image where the scene's depth was not among the program's tables
// (no point, no normal, so no reflected direction): each texel takes the
// light the points around the surface seen there hold, whatever its
// direction, and the room's slow mean before any point was gathered.
// `level` and `constant` as above.
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void bound_light(uint3 at : SV_DispatchThreadID, uint tid : SV_GroupIndex) {
    if (tid == 0) bound_held = visible_turn_hold();
    GroupMemoryBarrierWithGroupSync();
    uint w, h;
    reflected.GetDimensions(w, h);
    if (at.x >= w || at.y >= h) return;
    float3 found = stable_miss(cells[CELLS], cells[MEAN_META + 2], level);
    if (no_ray != 0) {
        float limit = dot(found, LUMA) * 1.25;
        found = max(found, min(bound_held * max(level, 0.0), limit));
    } else {
        found = max(found, bound_held * max(level, 0.0));
    }
#ifdef WORLD_BOUND
    uint2 q=min(uint2((float2(at.xy)+.5)*float2(TX,TY)/float2(w,h)),uint2(TX-1,TY-1));
    float4 extra=cells[WORLD_RESULT+q.y*TX+q.x];
    if(extra.w>0 && finite4(extra) && any(extra.rgb>0)) {
        float z=camera_seen(int2((float2(at.xy)+.5)*float2(width,height)/float2(w,h))).z;
        float compatible=1.0-smoothstep(.04,.12,abs(z-extra.w)/max(z,.01));
        found+=extra.rgb*compatible*max(level,0.0);
    }
#endif
#ifdef SKY
    // Outdoors a missed reflection does see the sky the title put there.
    float2 sky = sky_open();
    found = max(found, cap_luma(reflected[at.xy], sky.y) * (0.6 * sky.x * max(level, 0.0)));
#endif
#ifdef BOUND_SKY
    reflected[at.xy] = mix_specular(found, reflected[at.xy], constant);
#else
    reflected[at.xy] = found;
#endif
}
#endif

#ifdef RAISE
RWTexture2D<uint> light : register(u0);
#ifdef SPEC_PROBE_CAP
#define RS_SPEC "RootConstants(num32BitConstants=40, b0), DescriptorTable(SRV(t0, flags=DESCRIPTORS_VOLATILE)), DescriptorTable(UAV(u0)), UAV(u1), UAV(u2), DescriptorTable(UAV(u3)), DescriptorTable(UAV(u4)), DescriptorTable(UAV(u5))"
#ifndef SPEC_CAP_MUL
#define SPEC_CAP_MUL 1.0
#endif
RWTexture2D<uint> spec_packed : register(u3);
RWTexture2D<uint> spec_trans : register(u4);
RWTexture2D<float3> spec_always : register(u5);
#endif
#ifndef AO_TAPS
#define AO_TAPS 12
#endif
#if AO_TAPS == 4
static const float2 AO_OFFSETS[4] = {
    float2(0.3535533906, 0.0000000000),
    float2(-0.4515443484, 0.4136516180),
    float2(0.0691161077, -0.7875423626),
    float2(0.5691425150, 0.7423459722)
};
#elif AO_TAPS == 6
static const float2 AO_OFFSETS[6] = {
    float2(0.2886751346, 0.0000000000),
    float2(-0.3686844390, 0.3377451471),
    float2(0.0564330626, -0.6430256419),
    float2(0.4647028560, 0.6061225857),
    float2(-0.8527868937, -0.1508459939),
    float2(0.8078341916, -0.5138779871)
};
#elif AO_TAPS == 8
static const float2 AO_OFFSETS[8] = {
    float2(0.2500000000, 0.0000000000),
    float2(-0.3192900902, 0.2924958774),
    float2(0.0488724659, -0.5568765411),
    float2(0.4024444785, 0.5249175570),
    float2(-0.7385351140, -0.1306364628),
    float2(0.6996049319, -0.4450313913),
    float2(-0.2340041582, 0.8704838045),
    float2(-0.4462713077, -0.8592682468)
};
#else
static const float2 AO_OFFSETS[12] = {
    float2(0.2041241452, 0.0000000000),
    float2(-0.2606992121, 0.2388219437),
    float2(0.0399039924, -0.4546878102),
    float2(0.3285948361, 0.4285931641),
    float2(-0.6030114935, -0.1066636711),
    float2(0.5712246176, -0.3633672655),
    float2(-0.1910626154, 0.7107473135),
    float2(-0.3643801251, -0.7015889996),
    float2(0.7905572032, 0.2887085760),
    float2(-0.8224417843, 0.3394940030),
    float2(0.3964696782, -0.8472377436),
    float2(0.2929848062, 0.9340734643)
};
#endif
float3 unpack(uint v) {
#ifdef FAST_RESOLVE
    float scale = asfloat((103u + (v >> 27)) << 23);
#else
    float scale = exp2(float(v >> 27) - 24.0);
#endif
    return float3(v & 511, (v >> 9) & 511, (v >> 18) & 511) * scale;
}
uint pack(float3 c) {
    c = finite3(c) ? clamp(c, 0.0, 65408.0) : 0.0;
    float top = max(c.r, max(c.g, c.b));
#ifdef FAST_RESOLVE
    uint e = uint(clamp(int((asuint(top) >> 23) & 255u) - 111, 0, 31));
    float scale = asfloat((151u - e) << 23);
    if (top * scale >= 511.5) { e = min(e + 1, 31u); scale = asfloat((151u - e) << 23); }
#else
    int e = clamp(int(floor(log2(max(top, 1e-9)))) + 16, 0, 31);
    float scale = exp2(float(24 - e));
    if (top * scale >= 511.5) { e = min(e + 1, 31); scale = exp2(float(24 - e)); }
#endif
    uint3 m = min(uint3(c * scale + 0.5), 511u);
    return m.r | (m.g << 9) | (m.b << 18) | (uint(e) << 27);
}

[RootSignature(RS)]
[numthreads(8, 8, 1)]
void raise_without_depth(uint3 at : SV_DispatchThreadID) {
    if (at.x >= width || at.y >= height || no_ray == 0) return;
    float4 room = cells[CELLS], recent = cells[MEAN_META + 2];
    float4 meta = cells[MEAN_META];
    if (!(room.a > 0.0 && recent.a > 0.0) || !finite3(room.rgb) || !finite3(recent.rgb)
        || !follows(meta) || time_ms - asuint(meta.w) > 1000u) return;
    float3 observed = min(max(room.rgb, 0.0), max(recent.rgb, 0.0));
    float luminance = dot(observed, LUMA);
    float adaptive = FLOOR > 0.0 ? min(FLOOR, max(min(FLOOR, 0.01), luminance * 0.25)) : 0.0;
    float3 estimate = cap_luma(max(observed * (0.35 * level), adaptive * float3(1.0, 0.96, 0.92)), 0.15);
    int2 p = int2(at.xy);
    float3 was = unpack(light[p]);
    light[p] = pack(max(was, estimate));
}

#ifdef SPEC_PROBE_CAP
[RootSignature(RS_SPEC)]
#else
[RootSignature(RS)]
#endif
[numthreads(8, 8, 1)]
void raise(uint3 at : SV_DispatchThreadID) {
    float2 size = float2(width, height);
    if (at.x >= width || at.y >= height) return;
    int2 p = int2(at.xy);
    float3 c = seen(p, size);
    float3 l = seen(p + int2(-1, 0), size), r = seen(p + int2(1, 0), size);
    float3 u = seen(p + int2(0, -1), size), d = seen(p + int2(0, 1), size);
    float3 dx = abs(l.z - c.z) < abs(r.z - c.z) ? c - l : r - c;
    float3 dy = abs(u.z - c.z) < abs(d.z - c.z) ? c - u : d - c;
    float3 n = normalize(cross(dy, dx) + float3(0, 0, -1e-9));
    if (dot(n, c) > 0.0) n = -n;
    // How open it is (as in beloooo's cd9f78ce).
    float open = 1.0;
    float px = min(radius * size.y / (2.0 * tan_y * c.z), 128.0);
    float noise = frac(52.9829189 * frac(dot(float2(p), float2(0.06711056, 0.00583715))));
    if (strength > 0.0 && px >= 1.5 && c.z < 400.0) {
        float sum = 0.0;
        const int N = AO_TAPS;
        float si, co;
        sincos(noise * 6.2831853, si, co);
        [unroll]
        for (int i = 0; i < N; i++) {
            float2 v0 = AO_OFFSETS[i];
            float2 o = float2(co * v0.x - si * v0.y, si * v0.x + co * v0.y) * px;
            float3 v = seen(p + int2(round(o)), size) - c;
            float vv = dot(v, v);
            float over = dot(v, n) - 0.004 * c.z - 0.005;
            #ifdef FAST_RESOLVE
            sum += max(over, 0.0) * rsqrt(vv + 1e-6) * saturate(1.0 - vv / (radius * radius));
#else
            sum += max(over, 0.0) / sqrt(vv + 1e-6) * saturate(1.0 - vv / (radius * radius));
#endif
        }
        open = max(saturate(1.0 - strength * 2.0 * sum / N), 0.55);
    }
    open = isnan(open) || isinf(open) ? 1.0 : saturate(open);
    float3 found;
    if (constant > 0.0) {
        found = float3(1.0, 0.98, 0.94) * constant * open;
        light[p] = pack(found);
        return;
    }
    // Preserve the title's light until a keep and gather have executed.
    if (cells[CELLS].a == 0.0 || points[POINTS_READY].x == 0.0) return;
    // Between the four points around, those at its own depth first; which
    // four is dithered a little.
    uint2 grid = ready_grid();
    float2 g = (float2(p) + 0.5) / size * float2(grid) - 0.5 + (noise - 0.5) * 0.5;
    int2 g0 = int2(floor(g));
    float2 f = g - float2(g0);
    float4 sr = 0, sg = 0, sb = 0;
    float4 traced = 0;
    bool trace_valid = hybrid != 0 && history_valid() && all(grid == uint2(TX, TY));
    float sum = 0;
    for (int k = 0; k < 4; k++) {
        int2 q = clamp(g0 + int2(k & 1, k >> 1), int2(0, 0), int2(grid) - 1);
        #ifdef PROBE_Z_CACHE
        float z = cells[PROBE_DEPTH + q.y * grid.x + q.x].x;
#else
        float z = seen(int2((float2(q) + 0.5) * size / float2(grid)), size).z;
#endif
        float2 b = float2(k & 1 ? f.x : 1 - f.x, k >> 1 ? f.y : 1 - f.y);
        float w = (b.x * b.y + 1e-3) / (0.02 + abs(z - c.z) / c.z);
        uint at0 = (q.y * grid.x + q.x) * 3;
        sr += w * points[at0];
        sg += w * points[at0 + 1];
        sb += w * points[at0 + 2];
        if (trace_valid) {
            float relative_depth = abs(z - c.z) / max(c.z, 1e-6);
            float compatible = 1.0 - smoothstep(0.03, 0.10, relative_depth);
            float4 ray = cells[TRACE + q.y * TX + q.x];
            if (finite4(ray)) traced += w * compatible * ray;
        }
        sum += w;
    }
    float3 total_light = float3(sr.w, sg.w, sb.w) / sum;
    found = total_light + 1.2 * float3(dot(sr.xyz, n), dot(sg.xyz, n), dot(sb.xyz, n)) / sum;
    found = clamp(found, 0.2 * total_light, 2.5 * total_light);
    float3 room = cells[CELLS].rgb;
    room = any(isnan(room)) || any(isinf(room)) ? 0.0 : max(room, 0.0);
    float3 room_light = no_ray != 0 ? min(room, max(found, 0.0)) : room;
    float4 steady = steady_room();
    float in_room = steady.w / max(ROOM_SHARE, 1e-3);
    found = lerp(lerp(found, room_light, MEAN_SHARE), lerp(found, steady.rgb, steady.w), in_room) * level * open;
    // The floor below too: its light and its tint were the view's.
    room = lerp(room, steady.rgb, in_room);
    if (trace_valid) {
        traced /= max(sum, 1e-6);
        found = blend_trace(found, traced, level * open);
    }
    // Indoor dark-scene safety floor: when no direct light/sun is visible on screen
    // (e.g., interior cutscene close-ups), screen-space radiance decays toward 0.
    // Keep a gentle room-tinted GI floor (modulated by depth AO `open`) so faces
    // and rooms never collapse to pitch black, while bright outdoors (found >> 1.0)
    // stays completely untouched.
    float3 floor_tint = float3(1.0, 0.96, 0.92);
    float room_luma = dot(room, LUMA);
    room_luma = isnan(room_luma) || isinf(room_luma) ? 0.0 : room_luma;
    if (room_luma > 1e-4) {
        float3 room_chroma = clamp(room / room_luma, 0.65, 1.45);
        floor_tint = lerp(floor_tint, room_chroma, 0.35);
    }
    // Minimal non-RT dark-cutscene safety floor: scales proportionally with
    // `room_luma` (capped at `FLOOR`, default 0.15) with a tiny 0.01 minimum so
    // pitch-black non-RT interior cutscenes never collapse to 0.0, while daytime,
    // indoor, and night lighting retain their scene-dependent variation.
    float adaptive_floor = (FLOOR > 0.0)
        ? min(FLOOR, max(min(FLOOR, 0.01), room_luma * 0.25))
        : 0.0;
    float3 floor_light = floor_tint * (adaptive_floor * open);
    if (no_ray != 0) floor_light = max(floor_light, points[POINTS_READY].w * level * open);
    found = (isnan(found) || isinf(found)) ? floor_light : max(found, floor_light);
    float3 was = unpack(light[p]);
    was = (isnan(was) || isinf(was)) ? 0.0 : max(was, 0.0);
    // Magenta/violet garbage the probes' memory held (green far under red and
    // blue): dropped, as VIctory-Belobug-AMD does (ambient.rs, "Filter magenta
    // garbage probes"). Seen on an RTX 5080 as a purple-blue glow on a lit
    // sheet of paper in the prison cell; not an AMD-only fault.
    if (was.g < 0.5 * min(was.r, was.b) && max(was.r, was.b) > 0.02) was = 0.0;
    // And the bluer kind of it (blue over 2.5x green and over red): left as
    // a faint violet by the line above. The sky's light keeps green above
    // 0.4x blue, sunsets keep blue low, so neither is touched.
    if (was.b > 2.5 * was.g && was.b > was.r && was.b > 0.02) was = 0.0;
    if ((chroma_scrub & 1) != 0) {
        // Opt-in chromatic probe-garbage scrub (`LARP_AMBIENT_CHROMA_SCRUB=1`):
        // acid-green (> 2.5x max(r, b)) and electric-cyan (r < 0.35 * min(g, b))
        // spikes left by unbuilt/stale screen probes on thin foliage edges.
        // Daylight, blue sky, coastal/deep water tones, warm sunset/lamp light,
        // and natural foliage bounce stay within these channel ratios.
        if (was.g > 2.5 * max(was.r, was.b) && was.g > 0.02) was = 0.0;
        if (was.r < 0.35 * min(was.g, was.b) && max(was.g, was.b) > 0.02) was = 0.0;
    }
    // What the program left counts as far as it can be true: the sky's light
    // outdoors, not the blocks of other memory.
    float3 left = was;
    was = limit_probe_light(was, found, most, no_ray);
    // Outdoors the title's own light is the sky's, which a view of the ground
    // does not show: it may reach half the sky's luminance, whatever is seen.
    float2 sky = sky_open();
    was = max(was, cap_luma(left, 0.5 * sky.x * sky.y * open));
    was = max(was, sky_light(n) * open);
    // Never under `least` times the estimate (1 without rays; the band's with them).
    float3 now = max(was, found * least);
#ifdef TURN_DIFFUSE
    // Only lift weak diffuse light. Keep the specular cap tied to the original estimate.
    float4 stamp = cells[MEAN_META];
    // Resolve can run before the current frame's radiance pass.
    bool fresh = follows(stamp);
    if (no_ray != 0 && stamp.z == 1.0 && fresh && time_ms - asuint(stamp.w) <= 500u) {
        float support = cells[MEAN_META + 1].w * level * open;
        if (finite1(support) && support > 0.0 && dot(now, LUMA) < support)
            now = lerp(now, max(now, support), 1.0 - smoothstep(0.5 * support, support, dot(now, LUMA)));
    }
#endif
    light[p] = pack(now);
#ifdef SPEC_PROBE_CAP
    if (no_ray != 0 && SPEC_CAP_MUL > 0.0) {
        // Without RT, missed screen-probe rays inject raw sky radiance (20-60+ HDR)
        // into rough/skin specular GI (`outSpec2P`, `outSpecP`, `outSpecAlways`),
        // turning characters near windows cold silver-white. Bound each non-zero
        // texel per-channel by the local scene estimate while leaving zeroed SSR
        // pixels untouched.
        float3 scap = max(found, 0.0) * SPEC_CAP_MUL;
        uint sp2 = spec_packed[p];
        if (sp2 != 0u) {
            float3 s = unpack(sp2);
            if (any(s > scap)) spec_packed[p] = pack(min(s, scap));
        }
        uint spt = spec_trans[p];
        if (spt != 0u) {
            float3 s = unpack(spt);
            if (any(s > scap)) spec_trans[p] = pack(min(s, scap));
        }
        float3 sa = spec_always[p];
        if (!finite3(sa) || any(sa > scap)) {
            float3 s = finite3(sa) ? max(sa, 0.0) : 0.0;
            spec_always[p] = min(s, scap);
        }
    }
#endif
    if (once > 0.0) {
        // At the places the next keep reads, the share of the light that is
        // the title's own.
        float2 gc = (float2(p) + 0.5) / size * float2(CX, CY);
        uint2 cell = min(uint2(gc), uint2(CX - 1, CY - 1));
        uint2 k = min(uint2((gc - float2(cell)) * 5.0), uint2(4, 4));
        uint2 q = uint2((float2(cell) + (float2(k) + 0.5) / 5.0) * size / float2(CX, CY));
        if (q.x == uint(p.x) && q.y == uint(p.y)) {
            float share = dot(was, LUMA) / max(dot(now, LUMA), 1e-6);
            cells[SHARES + (cell.y * CX + cell.x) * 25 + k.y * 5 + k.x] = float4(share, 1.0, 0.0, 0.0);
        }
    }
}
#endif
"#;

/// The passes' root constants (the `Set` cbuffer of [`SOURCE`]), and the
/// places in them of the band's top and floor (`most`, `least`).
const WORDS: usize = 40;
const MOST: usize = 9;
const LEAST: usize = 13;

/// Bytes of the cells' buffer and of the points'.
const CELLS: u64 = 64 * 36;
const CELL_BYTES: u64 = (2 * CELLS + 1 + 25 * CELLS + 12 + 2 * 320 * 180 + 80 * 45 + 4 + 2 * (CELLS / 4) + 2 * CELLS + 1 + 12 + 2 * CELLS + 3 + 8 + 80 * 45 + 160 * 90 + 4) * 16;
// Includes the readiness element at POINTS_READY in the shaders.
const POINT_BYTES: u64 = (160 * 90 * 3 + 1) * 16;

/// `LARP_AMBIENT_AIR_ROOM=1` (off by default; read once, when the passes are made): the air
/// pass (`clear_air`, after the title's local-light inscattering volume) holds the air near the
/// camera to the lesser of the room's light and the light of the surface seen in that direction,
/// instead of the room's light alone. Without it, in a dark interior whose room mean is raised by a
/// menu's white text, a lamp or the outdoors of the last seconds, the near air may glow up to that
/// mean: a milky green veil over garages, bedrooms at night and the wardrobe and mod-shop menus with
/// ray tracing off (old GitHub issue #1395). Towards a bright window the cap still rises with the
/// distance to the window's light, so daylight haze and sunbeams outdoors stay. Port of
/// dheerajc8073's fork commit 23e8243c3, where it was unconditional.
/// Minimum indirect GI floor for non-RT dark cutscenes (`LARP_AMBIENT_FLOOR`;
/// defaults to 0.15 when ray tracing is off, scaled by scene luminance so
/// the floor varies with the estimated scene luminance).
fn floor_level() -> f32 {
    static FLOOR: OnceLock<f32> = OnceLock::new();
    *FLOOR.get_or_init(|| {
        if let Ok(v) = std::env::var("LARP_AMBIENT_FLOOR") {
            return v.trim().parse::<f32>().ok().filter(|x| x.is_finite() && *x >= 0.0).unwrap_or(0.0);
        }
        if !crate::rt::on() { 0.15 } else { 0.0 }
    })
}

/// `LARP_AMBIENT_SKY` (on without ray tracing; `0` puts it out): outdoors the title's own
/// indirect light and missed reflections may be as bright as the sky last seen, instead of at most
/// 1.5 times what is on screen, which darkened shaded ground and walls as the sky left the view.
/// Indoors (little sky above the horizon) nothing changes. `tour` switches it every
/// [`SKY_TOUR_MS`] while the title runs, to compare both in one place.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Sky {
    Off,
    On,
    Tour,
}

const SKY_TOUR_MS: u64 = 8_000;

fn parse_sky(set: &str) -> Sky {
    match set.trim().to_ascii_lowercase().as_str() {
        "0" | "off" | "no" | "false" => Sky::Off,
        "tour" => Sky::Tour,
        _ => Sky::On,
    }
}

fn sky_set() -> Sky {
    static SET: OnceLock<Sky> = OnceLock::new();
    *SET.get_or_init(|| {
        if crate::rt::on() { Sky::Off } else { parse_sky(&std::env::var("LARP_AMBIENT_SKY").unwrap_or_default()) }
    })
}

/// `LARP_AMBIENT_ROOM` (on with `LARP_AMBIENT_SKY`; `0` puts it out): indoors most of the
/// estimate is the room's own light, kept over some seconds of views and little moved by a
/// patch of sun or a window, instead of what the view of the moment shows: a room went from
/// grey to orange and four times brighter by turning the camera (22 Dec).
///
/// Diagnostics builds: `@<file>` is read again every two seconds: `0`, `1`, or
/// `<share> <knee> <seconds>` ([`RoomLight`]), to settle them in one run.
fn room_asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        sky_asked() && parse_sky(&std::env::var("LARP_AMBIENT_ROOM").unwrap_or_default()) != Sky::Off
    })
}

/// How the room's own light is made: its share of the estimate, the light a cell gives half
/// of (what is brighter counts for ever less) and the seconds it takes.
#[derive(Clone, Copy, PartialEq, Debug)]
struct RoomLight {
    share: f32,
    knee: f32,
    seconds: f32,
}

impl RoomLight {
    /// Knee: a mean under 0.5 left the house four times darker than the plain one (22 Dec:
    /// 0.02 for 0.3), nearly all of a room's light coming from its windows.
    const USUAL: Self = Self { share: 0.65, knee: 4.0, seconds: 12.0 };
    const OFF: Self = Self { share: 0.0, ..Self::USUAL };

    /// In the shaders' word: bits 8 to 15 the knee, 16 to 23 the seconds, 24 to 31 the share.
    fn word(self) -> u32 {
        let byte = |v: f32, most: f32| (v.clamp(0.0, 1.0) * most).round() as u32;
        byte(self.knee * 16.0 / 255.0, 255.0) << 8 | byte(self.seconds * 8.0 / 255.0, 255.0) << 16 | byte(self.share, 255.0) << 24
    }

    #[cfg(any(test, feature = "diagnostics"))]
    fn read(text: &str) -> Option<Self> {
        let mut n = text.split_whitespace().map(|v| v.parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0));
        match (n.next(), n.next(), n.next(), n.next()) {
            (Some(Some(0.0)), None, ..) => Some(Self::OFF),
            (Some(Some(1.0)), None, ..) => Some(Self::USUAL),
            (Some(Some(share)), Some(Some(knee)), Some(Some(seconds)), None) => Some(Self { share, knee, seconds }),
            _ => None,
        }
    }
}

fn room_now() -> RoomLight {
    if !room_asked() {
        return RoomLight::OFF;
    }
    #[cfg(feature = "diagnostics")]
    {
        use std::time::{Duration, Instant};
        static FILE: OnceLock<Option<String>> = OnceLock::new();
        static LAST: std::sync::Mutex<(Option<Instant>, RoomLight)> = std::sync::Mutex::new((None, RoomLight::USUAL));
        let file = FILE.get_or_init(|| std::env::var("LARP_AMBIENT_ROOM").ok()?.trim().strip_prefix('@').map(str::to_owned));
        if let Some(file) = file {
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            if last.0.is_none_or(|at| at.elapsed() >= Duration::from_secs(2)) {
                let now = std::fs::read_to_string(file).ok().and_then(|t| RoomLight::read(&t)).unwrap_or(last.1);
                if last.0.is_none() || now != last.1 {
                    tracing::info!(?now, "the room's own light (LARP_AMBIENT_ROOM)");
                }
                *last = (Some(Instant::now()), now);
            }
            return last.1;
        }
    }
    RoomLight::USUAL
}

fn sky_asked() -> bool {
    sky_set() != Sky::Off
}

fn sky_now() -> bool {
    match sky_set() {
        Sky::Off => false,
        Sky::On => true,
        Sky::Tour => {
            static LAST: AtomicU64 = AtomicU64::new(u64::MAX);
            let turn = crate::host::now_ms() / SKY_TOUR_MS;
            let on = turn % 2 == 1;
            if LAST.swap(turn, AtomicOrdering::Relaxed) != turn {
                tracing::info!(on, "sky light tour (LARP_AMBIENT_SKY=tour)");
            }
            on
        }
    }
}

fn air_room_asked() -> bool {
    match std::env::var_os("LARP_AMBIENT_AIR_ROOM") {
        Some(v) => v == "1",
        None => !crate::rt::on(),
    }
}

struct HybridPass {
    snapshot: ID3D12PipelineState,
    link: ID3D12PipelineState,
    trace: ID3D12PipelineState,
}

struct PerfPass {
    gather: ID3D12PipelineState,
    raise: ID3D12PipelineState,
    probes: u32,
}

struct SpecRaisePass {
    root: ID3D12RootSignature,
    raise: ID3D12PipelineState,
}

struct WorldPass {
    keep: ID3D12PipelineState,
    place: ID3D12PipelineState,
    update: ID3D12PipelineState,
    reflect: ID3D12PipelineState,
    bound: ID3D12PipelineState,
}

pub(crate) fn world_cache_asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LARP_AMBIENT_WORLD_CACHE").is_some_and(|v| v == "1"))
}

struct Pass {
    root: ID3D12RootSignature,
    keep: ID3D12PipelineState,
    mean: ID3D12PipelineState,
    place: ID3D12PipelineState,
    gather: ID3D12PipelineState,
    compact: Option<ID3D12PipelineState>,
    perf: Option<PerfPass>,
    hybrid: Option<HybridPass>,
    world: Option<WorldPass>,
    raise: ID3D12PipelineState,
    spec_raise: Option<SpecRaisePass>,
    raise_without_depth: Option<ID3D12PipelineState>,
    air: ID3D12PipelineState,
    reflect: Option<ID3D12PipelineState>,
    /// `None`: it did not compile (the others stand all the same).
    bound: Option<ID3D12PipelineState>,
    cells: ID3D12Resource,
    points: ID3D12Resource,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn turn_hold_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("LARP_AMBIENT_TURN_HOLD")
            .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
    })
}

fn make(device: &ID3D12Device, buffer: impl Fn(u64) -> Option<ID3D12Resource>) -> windows::core::Result<Pass> {
    let mut root: Option<ID3D12RootSignature> = None;
    let turn_hold_def = if !turn_hold_enabled() {
        ""
    } else if std::env::var("LARP_AMBIENT_TURN_DIFFUSE").as_deref() == Ok("1") {
        "#define TURN_HOLD\n#define TURN_DIFFUSE\n"
    } else {
        "#define TURN_HOLD\n"
    };
    let sky_def = if room_asked() {
        "#define SKY\n#define ROOM_LIGHT\n"
    } else if sky_asked() {
        "#define SKY\n"
    } else {
        ""
    };
    if room_asked() {
        tracing::info!("a room keeps its own light (LARP_AMBIENT_ROOM=1)");
    }
    if sky_asked() {
        tracing::info!("the sky's light is kept outdoors (LARP_AMBIENT_SKY=1)");
    }
    let mut pipeline = |part: &str, entry| -> windows::core::Result<ID3D12PipelineState> {
        let code = crate::host::compile(
            &format!("#define {part}\n{turn_hold_def}{sky_def}#define HOLD {:?}\n#define FLOOR {:?}\n{SOURCE}", hold(), floor_level()),
            entry,
            s!("cs_5_1"),
        )?;
        // SAFETY: the root signature is inside the shader; plain creations.
        unsafe {
            if root.is_none() {
                root = Some(device.CreateRootSignature(0, &code)?);
            }
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            device.CreateComputePipelineState(&desc)
        }
    };
    let keep = pipeline("KEEP", s!("keep"))?;
    let mean = pipeline("KEEP", s!("mean"))?;
    let (place, gather, compact) = if std::env::var_os("LARP_AMBIENT_COHERENT_GATHER").is_some_and(|v| v == "1") {
        match (pipeline("PLACE\n#define COHERENT_GATHER", s!("place")), pipeline("GATHER\n#define COHERENT_GATHER", s!("gather")), pipeline("COMPACT_CELLS", s!("compact_cells"))) {
            (Ok(place), Ok(gather), Ok(compact)) => (place, gather, Some(compact)),
            _ => (pipeline("PLACE", s!("place"))?, pipeline("GATHER", s!("gather"))?, None),
        }
    } else {
        (pipeline("PLACE", s!("place"))?, pipeline("GATHER", s!("gather"))?, None)
    };
    let probes = match std::env::var("LARP_AMBIENT_PROBE_GRID").as_deref() {
        Ok("48") => 48,
        Ok("64") => 64,
        _ => 80,
    };
    let fast_resolve = std::env::var_os("LARP_AMBIENT_FAST_RESOLVE").is_some_and(|v| v == "1");
    let ao_taps = match std::env::var("LARP_AMBIENT_AO_TAPS").as_deref() {
        Ok("4") => 4,
        Ok("6") => 6,
        Ok("8") => 8,
        _ => 12,
    };
    let perf = if (fast_resolve || probes != 80 || ao_taps != 12) && !crate::rt::on() {
        (|| -> windows::core::Result<PerfPass> {
            let mut gather_define = format!("GATHER\n#define PERF_PROBES {probes}");
            if compact.is_some() { gather_define.push_str("\n#define COHERENT_GATHER"); }
            if fast_resolve { gather_define.push_str("\n#define PROBE_Z_CACHE"); }
            let mut raise_define = format!("RAISE\n#define AO_TAPS {ao_taps}");
            if fast_resolve { raise_define.push_str("\n#define PROBE_Z_CACHE\n#define FAST_RESOLVE"); }
            Ok(PerfPass {
                gather: pipeline(&gather_define, s!("gather"))?,
                raise: pipeline(&raise_define, s!("raise"))?,
                probes,
            })
        })().inspect_err(|e| tracing::warn!(error=%e, "optimized probe pipelines not available; keeping original grid")).ok()
    } else { None };
    let world = if world_cache_asked() && !crate::rt::on() {
        (|| -> windows::core::Result<WorldPass> {
            Ok(WorldPass {
                keep: pipeline("KEEP\n#define WORLD_CACHE", s!("keep"))?,
                place: pipeline(if compact.is_some() { "PLACE\n#define WORLD_CACHE\n#define COHERENT_GATHER" } else { "PLACE\n#define WORLD_CACHE" }, s!("place"))?,
                update: pipeline("WORLD_UPDATE", s!("world_update"))?,
                reflect: pipeline("WORLD_REFLECT", s!("world_reflect"))?,
                bound: pipeline(if specular().is_some_and(|s| s.sky > 0.0) { "BOUND\n#define WORLD_BOUND\n#define BOUND_SKY" } else { "BOUND\n#define WORLD_BOUND" }, s!("bound_light"))?,
            })
        })().inspect_err(|e| tracing::warn!(error = %e, "world lighting cache unavailable; keeping neutral reflection fill")).ok()
    } else { None };
    let hybrid = if std::env::var_os("LARP_AMBIENT_HISTORY").is_some_and(|v| v == "1") { (|| -> windows::core::Result<HybridPass> {
        Ok(HybridPass {
            snapshot: pipeline("SNAPSHOT", s!("snapshot"))?,
            link: pipeline("LINK_HISTORY", s!("link_history"))?,
            trace: pipeline("TRACE_DIFFUSE", s!("trace_diffuse"))?,
        })
    })().inspect_err(|e| tracing::warn!(error = %e, "no history-aware diffuse light; keeping the spatial estimate")).ok() } else { None };
    let raise = pipeline("RAISE", s!("raise"))?;
    let spec_cap = spec_probe_cap();
    let spec_raise = if !crate::rt::on() && spec_cap > 0.0 {
        (|| -> windows::core::Result<SpecRaisePass> {
            let mut defs = String::from("RAISE\n#define SPEC_PROBE_CAP\n");
            defs.push_str(&format!("#define SPEC_CAP_MUL {spec_cap:?}\n"));
            if perf.is_some() {
                defs.push_str(&format!("#define AO_TAPS {ao_taps}\n"));
                if fast_resolve {
                    defs.push_str("#define PROBE_Z_CACHE\n#define FAST_RESOLVE\n");
                }
            }
            let code = crate::host::compile(
                &format!("#define {defs}{turn_hold_def}{sky_def}#define HOLD {:?}\n#define FLOOR {:?}\n{SOURCE}", hold(), floor_level()),
                s!("raise"),
                s!("cs_5_1"),
            )?;
            // SAFETY: RS_SPEC is embedded inside the shader bytecode; plain D3D12 creations.
            unsafe {
                let spec_root: ID3D12RootSignature = device.CreateRootSignature(0, &code)?;
                let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&spec_root),
                    CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                    ..Default::default()
                };
                Ok(SpecRaisePass { root: spec_root, raise: device.CreateComputePipelineState(&desc)? })
            }
        })()
            .inspect_err(|e| tracing::warn!(error = %e, "screen-probe specular GI cap unavailable; keeping standard diffuse raise"))
            .ok()
    } else {
        None
    };
    let raise_without_depth = if larp_shader::emit::host_is_amd() && larp_shader::emit::mesh_emulation() && !crate::rt::on() {
        pipeline("RAISE", s!("raise_without_depth"))
            .inspect_err(|error| tracing::warn!(%error, "depth-free diffuse recovery unavailable"))
            .ok()
    } else { None };
    let air = pipeline(if air_room_asked() { "AIR\n#define AIR_ROOM" } else { "AIR" }, s!("clear_air"))?;
    let reflect = if fill_asked() { None } else { pipeline("REFLECT", s!("reflect_light")).ok() };
    let bound = if specular().is_some_and(|s| s.sky > 0.0) {
        pipeline("BOUND\n#define BOUND_SKY", s!("bound_light")).or_else(|_| pipeline("BOUND", s!("bound_light")))
    } else {
        pipeline("BOUND", s!("bound_light"))
    }
        .inspect_err(|e| tracing::warn!(error = %e, "no stand-in for reflections without the scene's depth"))
        .ok();
    let made = |bytes| buffer(bytes).ok_or_else(windows::core::Error::empty);
    Ok(Pass {
        root: root.ok_or_else(windows::core::Error::empty)?,
        keep,
        mean,
        place,
        gather,
        compact,
        perf,
        hybrid,
        world,
        raise,
        spec_raise,
        raise_without_depth,
        air,
        reflect,
        bound,
        cells: made(CELL_BYTES)?,
        points: made(POINT_BYTES)?,
    })
}

static PASS: OnceLock<Option<Pass>> = OnceLock::new();

fn build() -> Option<Pass> {
    let host = host()?;
    // Readiness starts at zero in fresh committed buffers.
    make(&host.device, |bytes| host.uav_buffer_now(bytes))
        .inspect_err(|e| tracing::warn!(error = %e, "no stand-in for the indirect light"))
        .ok()
}

/// Whether the passes are made by a thread of ours and left out until they
/// are (`LARP_AMBIENT_ASIDE=1`). Made by the list thread that first wants
/// them, the seven creations took the driver as long as the title's own
/// pipelines in a run with an empty cache, tens of seconds; the list threads
/// behind it waited too, the submission they were translating stood at the
/// head of the line, and the present behind it with the title's thread in it
/// past the title's 30 s watchdog.
fn aside() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| match std::env::var("LARP_AMBIENT_ASIDE") {
        Ok(v) => v.trim() != "0",
        Err(_) => true,
    })
}

/// Has the passes made while the title still loads (it makes its upscaler's
/// context long before its first world): asked for by the first world, they took
/// ten seconds on an RX 5600 XT, and the room it opens in was black till then.
/// Only where the stand-in is known to run, a card without mesh shaders or rays.
pub(crate) fn prepare() {
    if larp_shader::emit::host_is_amd() && larp_shader::emit::mesh_emulation() && aside() && on(Role::Resolve) {
        let _ = pass();
    }
}

fn pass() -> Option<&'static Pass> {
    if !aside() {
        return PASS.get_or_init(build).as_ref();
    }
    static ASKED: std::sync::Once = std::sync::Once::new();
    ASKED.call_once(|| {
        let made = std::thread::Builder::new()
            .name("darner-ambient".into())
            .spawn(|| {
                let began = std::time::Instant::now();
                PASS.get_or_init(build);
                tracing::info!(
                    ms = began.elapsed().as_millis() as u64,
                    "the passes of the stand-in for the indirect light are made"
                );
            });
        if let Err(e) = made {
            tracing::warn!(error = %e, "no thread to make the stand-in for the indirect light");
            let _ = PASS.set(None);
        }
    });
    PASS.get()?.as_ref()
}

/// For the light of a mirror's view ([`crate::mirror`]): what the resolve's
/// stand-in gives a room, to be given to the mirror's view too. The cells
/// (their last one the slow mean of the light the picture sends out) and the
/// points (each colour's light at a place of the picture, in `w`), both
/// buffers in the unordered access state; the share of the estimate and the
/// constant. `None` while the stand-in is off or its passes are unavailable.
pub(crate) fn around() -> Option<(&'static ID3D12Resource, &'static ID3D12Resource, f32, f32)> {
    let (level, constant) = match set() {
        Set::Off => return None,
        Set::Estimate(level) => (level, 0.0),
        Set::Constant(level) => (0.0, level),
    };
    let pass = pass()?;
    Some((&pass.cells, &pass.points, level, constant))
}

/// The kept state of the sky and the room's light, in the log every two seconds (builds with
/// diagnostics, `LARP_AMBIENT_SKY` set): copied after the pass that writes it and read later,
/// without waiting; a torn read only spoils a line of the log.
#[cfg(feature = "diagnostics")]
fn sky_said(list: &HostList, cells: &ID3D12Resource) {
    struct Back(ID3D12Resource, *const [f32; 4]);
    // SAFETY: a buffer that stays mapped, only read here.
    unsafe impl Send for Back {}
    unsafe impl Sync for Back {}
    static BACK: OnceLock<Option<Back>> = OnceLock::new();
    static LAST: AtomicU64 = AtomicU64::new(0);
    let back = BACK.get_or_init(|| {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: 64,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
        let (mut made, mut at): (Option<ID3D12Resource>, _) = (None, std::ptr::null_mut());
        // SAFETY: plain object creation; a read-back buffer may stay mapped.
        unsafe {
            host()?
                .device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut made)
                .ok()?;
            made.as_ref()?.Map(0, None, Some(&mut at)).ok()?;
        }
        Some(Back(made?, at.cast()))
    });
    let Some(back) = back else { return };
    let now = crate::host::now_ms();
    let last = LAST.load(AtomicOrdering::Relaxed);
    if now.saturating_sub(last) >= 2_000
        && LAST.compare_exchange(last, now, AtomicOrdering::Relaxed, AtomicOrdering::Relaxed).is_ok()
    {
        // SAFETY: 64 mapped bytes.
        let [sky, room, hue, steady] = unsafe { back.1.cast::<[[f32; 4]; 4]>().read_volatile() };
        tracing::info!(on = sky_now(), outdoors = sky[0], light = sky[1], known = sky[2], far = sky[3], open = hue[3], ?hue, ?room, ?steady, "the kept sky");
    }
    let sky = CELL_BYTES - 4 * 16;
    let l = &list.list;
    // SAFETY: an open list; `cells` was just written through an unordered access view.
    unsafe {
        l.ResourceBarrier(&[crate::host::transition(cells, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        l.CopyBufferRegion(&back.0, 0, cells, sky, 16);
        l.CopyBufferRegion(&back.0, 16, cells, CELLS * 16, 16);
        l.CopyBufferRegion(&back.0, 32, cells, sky + 32, 32);
        l.ResourceBarrier(&[crate::host::transition(cells, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
    }
}

fn uav_barrier(list: &ID3D12GraphicsCommandList) {
    let barrier = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
    // SAFETY: an open list; the barrier names no resource.
    unsafe { list.ResourceBarrier(&[barrier]) };
}

fn parse_neutral(value: &str) -> Option<f32> {
    value.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0).map(|v| v.min(2.0))
}

pub(crate) fn neutral_level() -> Option<f32> {
    static LEVEL: OnceLock<Option<f32>> = OnceLock::new();
    *LEVEL.get_or_init(|| parse_neutral(&std::env::var("LARP_PROBE_NEUTRAL").unwrap_or_default()))
}

fn neutral_image(role: Role, desc: &D3D12_RESOURCE_DESC) -> bool {
    role == Role::Resolve
        && desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && desc.Format == windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_UINT
        && desc.SampleDesc.Count == 1
        && desc.DepthOrArraySize == 1
        && desc.Width > 0 && desc.Width <= u64::from(u32::MAX) && desc.Height > 0
}

/// A default UAV uses mip zero; explicit views must name a 2D R32_UINT
/// mip-zero colour plane so full-resource dispatch bounds are valid.
pub(crate) fn neutral_uav(words: Option<&[u32; 10]>) -> bool {
    words.is_none_or(|d| crate::resource::pc_format(d[0]) == 42 && d[1] == 4 && d[4] == 0 && d[5] == 0)
}

const NEUTRAL_SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=3, b0), DescriptorTable(UAV(u0))"
cbuffer Params : register(b0) { float level; uint width; uint height; };
RWTexture2D<uint> light : register(u0);
uint pack(float3 c) {
    float peak = max(c.r, max(c.g, c.b));
    int exponent = max(-16, int(floor(log2(max(peak, 1e-9))))) + 1;
    float scale = exp2(float(exponent - 9));
    uint3 m = uint3(floor(c / scale + 0.5));
    if (max(m.r, max(m.g, m.b)) > 511) {
        exponent++; scale *= 2; m = uint3(floor(c / scale + 0.5));
    }
    return (uint(exponent + 15) << 27) | m.r | (m.g << 9) | (m.b << 18);
}
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void neutral(uint3 at : SV_DispatchThreadID) {
    if (at.x >= width || at.y >= height) return;
    light[at.xy] = pack(float3(1.0, 0.98, 0.94) * level);
}
"#;

struct NeutralPass {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
}

fn make_neutral(device: &ID3D12Device) -> windows::core::Result<NeutralPass> {
    let code = crate::host::compile(NEUTRAL_SOURCE, s!("neutral"), s!("cs_5_1"))?;
    // SAFETY: the shader contains its root signature; the code lives through creation.
    unsafe {
        let root: ID3D12RootSignature = device.CreateRootSignature(0, &code)?;
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(&root),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        Ok(NeutralPass { root, pipeline: device.CreateComputePipelineState(&desc)? })
    }
}

/// Replaces only the diffuse probe UAV, before materials and the UI are composed.
/// Called after a direct nonempty dispatch, even when no matching depth exists.
pub(crate) fn neutral_after(list: &HostList, role: Role, desc: &D3D12_RESOURCE_DESC, image: D3D12_GPU_DESCRIPTOR_HANDLE) -> bool {
    let Some(level) = neutral_level().filter(|_| neutral_image(role, desc)) else { return false };
    // With rays (here only with `LARP_AMBIENT_RT`'s band, [`on`]) the
    // band's keep and raise run instead: the traced light is kept, not replaced.
    if crate::rt::on() {
        return false;
    }
    static PASS: OnceLock<Option<NeutralPass>> = OnceLock::new();
    let Some(pass) = PASS.get_or_init(|| {
        make_neutral(&host()?.device)
            .inspect_err(|error| tracing::warn!(%error, "neutral probe replacement unavailable"))
            .ok()
    }) else { return false };
    let words = [level.to_bits(), desc.Width as u32, desc.Height];
    let l = &list.list;
    // SAFETY: the title just wrote this UAV; its heap remains set and its
    // lifetime is held by the title's dispatch. No depth descriptor is bound.
    unsafe {
        uav_barrier(l);
        l.SetComputeRootSignature(&pass.root);
        l.SetComputeRoot32BitConstants(0, 3, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, image);
        l.SetPipelineState(&pass.pipeline);
        l.Dispatch((desc.Width as u32).div_ceil(8), desc.Height.div_ceil(8), 1);
        uav_barrier(l);
    }
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| tracing::info!(level, "neutral probe replacement recorded (LARP_PROBE_NEUTRAL)"));
    true
}

/// `LARP_AMBIENT_SPECULAR_BOUND=1` (off by default): a dispatch of the miss
/// program whose tables hold the rays' image and no depth of the picture is
/// followed all the same, by [`without_depth`].
///
/// Why: in the title's first minutes (the office of the opening, sessions
/// 2026-11-28 00:37 and 00:45) the place of the depth held a 1x1 texture and
/// no table entry was a depth of twice the image's size, so the stand-in ran
/// in no frame for about three minutes: 241 to 570 dispatches every ten
/// seconds left with the sky's light, in a room a hundred times darker. Skin,
/// glasses and eyes mirrored the sky.
fn bound_asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LARP_AMBIENT_SPECULAR_BOUND").is_some_and(|v| v == "1"))
}

/// `LARP_AMBIENT_SPECULAR_FILL=1` (off by default; with the reflection stand-in on): every
/// dispatch of the miss program for opaque and transparent surfaces is followed by
/// [`without_depth`], which gives every texel of the rays' image the light around, in place of the
/// estimate along the reflected direction and of the bound; and the opaque layer's program, left
/// out otherwise, runs (`draw.rs`, `sky_miss_left_out`).
///
/// Why: the rays' image is written in tiles, and only the miss program writes the tiles of rays
/// that found nothing. Left out (for the white grain of its sky light on floors), those tiles kept
/// bytes of earlier frames: pieces of the picture from other views and black blocks, read by every
/// glossy surface as a shimmer that moves with the camera (a blue bucket, blinds, a counter; a
/// fork's frame capture, 2026-11-28). The estimate along the reflected direction makes its normals
/// from the depth and is the grain itself on a floor seen at a grazing angle. The light around has
/// no direction and no texel of its own: nothing to be ragged. Port of the fill in advxrsary's
/// fork commit dd8979582 (fork PR #4347), where it was on by default.
pub(crate) fn fill_asked() -> bool {
    if specular().is_none() {
        return false;
    }
    match std::env::var_os("LARP_AMBIENT_SPECULAR_FILL") {
        Some(v) => v == "1",
        None => !crate::rt::on(),
    }
}

/// Validated screen-probe specular GI UAVs bound alongside [`Views::image`] for
/// [`Role::Resolve`] in non-RT mode (`outSpec2P`, `outSpecP`, `outSpecAlways`).
#[derive(Clone, Copy)]
pub(crate) struct SpecProbeViews {
    pub(crate) spec_packed: D3D12_GPU_DESCRIPTOR_HANDLE,
    pub(crate) spec_trans: D3D12_GPU_DESCRIPTOR_HANDLE,
    pub(crate) spec_always: D3D12_GPU_DESCRIPTOR_HANDLE,
}

/// What the passes read and write, as views in the heap the list has set.
pub(crate) struct Views {
    /// The image the title's program just wrote.
    pub(crate) image: D3D12_GPU_DESCRIPTOR_HANDLE,
    /// The scene's depth, for [`Role::Resolve`].
    pub(crate) depth: D3D12_GPU_DESCRIPTOR_HANDLE,
    /// The size of the image, and how many slices it has.
    pub(crate) size: [u32; 2],
    pub(crate) slices: u32,
    /// The size of the depth (the image's but for [`Role::Miss`]).
    pub(crate) depth_size: [u32; 2],
    pub(crate) history_depth: bool,
    /// Optional screen-probe specular GI UAVs for [`Role::Resolve`].
    pub(crate) spec_probes: Option<SpecProbeViews>,
}

/// For the line every ten seconds: what the stand-in for reflections did.
struct Said {
    /// Dispatches of the miss program with a pass recorded, frames they were
    /// in, and those left alone because of their layer or missing views.
    ran: AtomicU64,
    frames: AtomicU64,
    water: AtomicU64,
    not_ready: AtomicU64,
    /// Those followed without a depth ([`without_depth`]).
    bound: AtomicU64,
    last_frame: AtomicU64,
    /// Bit 0 opaque surfaces, 1 alpha, 2 water, 3 others.
    layers: AtomicU64,
}

static SAID_MISS: Said = Said {
    ran: AtomicU64::new(0),
    frames: AtomicU64::new(0),
    water: AtomicU64::new(0),
    not_ready: AtomicU64::new(0),
    bound: AtomicU64::new(0),
    last_frame: AtomicU64::new(u64::MAX),
    layers: AtomicU64::new(0),
};

/// What came of a dispatch of the miss program, counted for the line.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum MissNote {
    Ran(u32),
    Water,
    NotReady,
    /// Followed without a depth ([`without_depth`]).
    Bound,
}

/// Counts what came of a dispatch of the miss program; every ten seconds an
/// info line says it, so a run shows that the stand-in ran and where.
pub(crate) fn note_miss(note: MissNote) {
    use AtomicOrdering::Relaxed;
    if specular().is_none() {
        return;
    }
    let s = &SAID_MISS;
    match note {
        MissNote::Ran(layer) => {
            s.ran.fetch_add(1, Relaxed);
            s.layers.fetch_or(1 << layer.min(3), Relaxed);
            let frame = crate::frame::current();
            if s.last_frame.swap(frame, Relaxed) != frame {
                s.frames.fetch_add(1, Relaxed);
            }
        }
        MissNote::Water => {
            s.water.fetch_add(1, Relaxed);
        }
        MissNote::NotReady => {
            s.not_ready.fetch_add(1, Relaxed);
        }
        MissNote::Bound => {
            s.bound.fetch_add(1, Relaxed);
        }
    }
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let now = std::time::Instant::now();
    let Some(since) = *last else {
        *last = Some(now);
        return;
    };
    if now.duration_since(since).as_secs_f32() < 10.0 {
        return;
    }
    *last = Some(now);
    let layers = s.layers.swap(0, Relaxed);
    let named: Vec<&str> = [(1, "opaque"), (2, "alpha"), (4, "water"), (8, "other")]
        .iter()
        .filter(|(bit, _)| layers & bit != 0)
        .map(|(_, name)| *name)
        .collect();
    let Specular { share, sky } = specular().unwrap_or(Specular { share: 0.0, sky: 0.0 });
    tracing::info!(
        "a stand-in for reflections (LARP_AMBIENT_SPECULAR={share},{sky}) in the last {:.0} s: \
         {} frames, {} directional passes recorded after CS_RayMiss (surfaces: {}); {} of water or the alpha layer \
         and {} without usable views left as the title had them; {} depth-free passes recorded \
         (LARP_AMBIENT_SPECULAR_BOUND=1: now {})",
        now.duration_since(since).as_secs_f32(),
        s.frames.swap(0, Relaxed),
        s.ran.swap(0, Relaxed),
        if named.is_empty() { "none".to_owned() } else { named.join(", ") },
        s.water.swap(0, Relaxed),
        s.not_ready.swap(0, Relaxed),
        s.bound.swap(0, Relaxed),
        if bound_asked() { "on" } else { "off" },
    );
}

/// After a dispatch of the miss program whose tables hold the rays' image
/// (`views.image`) and no depth of the picture, in `list` with the program's
/// view heap set ([`bound_asked`]). No point and no normal can be had, so no
/// reflected direction: every texel takes the light the points gathered
/// around the surface seen there (last frame's, by its place on screen), and
/// the room's slow mean before any were gathered. The screen-space resolve
/// that comes next still writes what it found over it, as after [`after`].
/// Replaces the list's compute root signature and pipeline; false if it
/// recorded nothing. The pass leaves the image alone until the GPU has kept
/// a room mean.
pub(crate) fn without_depth(list: &HostList, views: &Views) -> bool {
    reflection_fill(list, views, false)
}

pub(crate) fn reflection_fill(list: &HostList, views: &Views, world_depth: bool) -> bool {
    let Some(Specular { share, sky }) = specular() else {
        return false;
    };
    if !(bound_asked() || fill_asked()) {
        return false;
    }
    let Some(pass) = pass() else {
        return false;
    };
    let Some(bound) = &pass.bound else {
        return false;
    };
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        tracing::info!(
            size = ?views.size,
            share,
            sky,
            "a stand-in for reflections without the scene's depth (LARP_AMBIENT_SPECULAR_BOUND=1)"
        );
    });
    crate::cardzones::own(list, "layer: ambient reflection miss fill");
    list.ambient_used();
    list.keep(&pass.cells);
    list.keep(&pass.points);
    let mut words = [0u32; WORDS];
    for (to, v) in words.iter_mut().zip([share, sky]) {
        *to = v.to_bits();
    }
    words[38] = u32::from(!crate::rt::on());
    if words[38] != 0 {
        let size = if world_depth { views.depth_size } else { views.size };
        words[6] = size[0];
        words[7] = size[1];
        camera_words(&mut words, size, crate::frame::current(), crate::dlssfg::current_camera());
    }
    let world = pass.world.as_ref().filter(|_| world_depth && words[17] != 0 && words[38] != 0);
    if world.is_some() {
        static WORLD_SAID: std::sync::Once = std::sync::Once::new();
        WORLD_SAID.call_once(|| tracing::info!("world lighting cache: validated opaque depth and camera; directional miss fill enabled"));
    }
    let l = &list.list;
    // SAFETY: an open list with the heap of the view set; the title's
    // program has just used the image through this view, so its texture is in the
    // state the view needs; the pass reads no depth (the table is given the
    // image's view, as the keep is: `draw.rs`); buffers the list keeps.
    unsafe {
        uav_barrier(l);
        l.SetComputeRootSignature(&pass.root);
        l.SetComputeRoot32BitConstants(0, WORDS as u32, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, if world.is_some() { views.depth } else { views.image });
        l.SetComputeRootDescriptorTable(2, views.image);
        l.SetComputeRootUnorderedAccessView(3, pass.cells.GetGPUVirtualAddress());
        l.SetComputeRootUnorderedAccessView(4, pass.points.GetGPUVirtualAddress());
        if let Some(w) = world {
            l.SetPipelineState(&w.reflect);
            l.Dispatch(10, 6, 1);
            uav_barrier(l);
            l.SetPipelineState(&w.bound);
        } else {
            l.SetPipelineState(bound);
        }
        l.Dispatch(views.size[0].div_ceil(8), views.size[1].div_ceil(8), 1);
        uav_barrier(l);
    }
    true
}

fn camera_words(words: &mut [u32; WORDS], size: [u32; 2], frame: u64, camera: Option<crate::dlssfg::Camera>) {
    words[15] = frame as u32;
    words[16] = (frame >> 32) as u32;
    words[17] = 0;
    words[39] = crate::host::now_ms() as u32;
    let Some(c) = camera else { return };
    if frame == 0 || size.contains(&0) || !c.matrix.iter().flatten().all(|v| v.is_finite()) {
        return;
    }
    let dot = |a: [f32; 4], b: [f32; 4]| (0..3).map(|i| a[i] * b[i]).sum::<f32>();
    let [right, up, back, at] = c.matrix;
    let unit = |v| (dot(v, v) - 1.0).abs() < 0.02;
    let square = |a,b| dot(a,b).abs() < 0.02;
    let near = c.near.min(c.far);
    let far = c.near.max(c.far);
    let tan = (c.fov_degrees.to_radians() * 0.5).tan();
    let aspect = size[0] as f32 / size[1] as f32;
    if !(unit(right) && unit(up) && unit(back) && square(right, up) && square(up, back) && square(back, right)
        && c.near.is_finite() && c.far.is_finite() && near.is_finite() && far.is_finite()
        && near > 0.0 && far > near && (near * far).is_finite()
        && c.fov_degrees.is_finite() && (1.0..175.0).contains(&c.fov_degrees)
        && tan.is_finite() && tan > 0.0 && c.aspect.is_finite() && c.aspect > 0.0
        && (aspect - c.aspect).abs() < 0.02 * c.aspect) {
        return;
    }
    words[17] = 1;
    words[18] = near.to_bits();
    words[19] = tan.to_bits();
    let forward = [-back[0], -back[1], -back[2], 0.0];
    for (i, row) in [right, up, forward, at].into_iter().enumerate() {
        for j in 0..4 {
            words[20 + i * 4 + j] = row[j].to_bits();
        }
    }
    words[36] = far.to_bits();
    words[37] = c.aspect.to_bits();
}

/// After the title's program of that role, in `list` with the program's view
/// heap set. Replaces the list's compute root signature and pipeline; false
/// if it recorded nothing.
static DIFFUSE_DEPTH_FREE: AtomicU64 = AtomicU64::new(0);

pub(crate) fn note_diffuse(role: Role, recorded: bool) {
    use AtomicOrdering::Relaxed;
    if crate::rt::on() || !larp_shader::emit::host_is_amd() || !larp_shader::emit::mesh_emulation()
        || !matches!(role, Role::Resolve | Role::Radiance) { return; }
    static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
    static LAST: AtomicU64 = AtomicU64::new(0);
    let i = usize::from(role == Role::Resolve) * 2 + usize::from(!recorded);
    COUNTS[i].fetch_add(1, Relaxed);
    let now = crate::host::now_ms();
    let last = LAST.load(Relaxed);
    if now.saturating_sub(last) < 10_000 || LAST.compare_exchange(last, now, Relaxed, Relaxed).is_err() { return; }
    tracing::info!(
        radiance_recorded = COUNTS[0].swap(0, Relaxed),
        radiance_skipped = COUNTS[1].swap(0, Relaxed),
        diffuse_recorded = COUNTS[2].swap(0, Relaxed),
        diffuse_skipped = COUNTS[3].swap(0, Relaxed),
        depth_free_recorded = DIFFUSE_DEPTH_FREE.swap(0, Relaxed),
        "AMD NoMesh ambient dispatch coverage"
    );
}

pub(crate) fn resolve_without_depth(list: &HostList, image: D3D12_GPU_DESCRIPTOR_HANDLE, size: [u32; 2]) -> bool {
    if crate::rt::on() || !larp_shader::emit::host_is_amd() || !larp_shader::emit::mesh_emulation() {
        return false;
    }
    let Set::Estimate(level) = set() else { return false };
    let Some(pass) = pass() else { return false };
    let Some(pipeline) = &pass.raise_without_depth else { return false };
    let mut words = [0u32; WORDS];
    words[0] = level.to_bits();
    words[6] = size[0];
    words[7] = size[1];
    words[38] = 1;
    camera_words(&mut words, size, crate::frame::current(), None);
    list.ambient_used();
    list.keep(&pass.cells);
    crate::cardzones::own(list, "layer: ambient depth-free diffuse");
    let l = &list.list;
    unsafe {
        uav_barrier(l);
        l.SetComputeRootSignature(&pass.root);
        l.SetComputeRoot32BitConstants(0, WORDS as u32, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(2, image);
        l.SetComputeRootUnorderedAccessView(3, pass.cells.GetGPUVirtualAddress());
        l.SetPipelineState(pipeline);
        l.Dispatch(size[0].div_ceil(8), size[1].div_ceil(8), 1);
        uav_barrier(l);
    }
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| tracing::info!(?size, "ambient: depth-free diffuse recovery recorded (fresh radiance only)"));
    DIFFUSE_DEPTH_FREE.fetch_add(1, AtomicOrdering::Relaxed);
    true
}

pub(crate) fn after(list: &HostList, role: Role, views: &Views) -> bool {
    let Some(pass) = pass() else {
        return false;
    };
    // The share of the estimate, and the constant (for reflections: the
    // share of the title's sky kept); the keep runs for either stand-in.
    let (level, constant) = match (role, set(), specular()) {
        (Role::Miss, _, Some(s)) => (s.share, s.sky),
        (Role::Miss, _, None) => return false,
        (Role::Radiance, Set::Off, Some(_)) => (0.0, 0.0),
        (_, Set::Off, _) => return false,
        (_, Set::Estimate(level), _) => (level, 0.0f32),
        (_, Set::Constant(level), _) => (0.0, level),
    };
    if role == Role::Air && (constant > 0.0 || air() == 0.0) {
        return false;
    }
    if role == Role::Alpha && (constant > 0.0 || alpha() == 0.0) {
        return false;
    }
    static SAID: Mutex<u32> = Mutex::new(0);
    {
        let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
        if *said < 5 {
            *said += 1;
            tracing::info!(?role, size = ?views.size, level, constant, "a stand-in for the indirect light");
        }
    }
    list.ambient_used();
    list.keep(&pass.cells);
    list.keep(&pass.points);
    let [strength, radius] = shade();
    let floats = [level, constant, strength, radius, 0.1, 0.45];
    let mut words = [0u32; WORDS];
    for (to, v) in words.iter_mut().zip(floats) {
        *to = v.to_bits();
    }
    let (least, most) = bounds();
    words[6] = views.depth_size[0];
    words[7] = views.depth_size[1];
    words[8] = 0.04f32.to_bits();
    words[MOST] = most.to_bits();
    words[10] = if role == Role::Alpha { alpha() } else { air() }.to_bits();
    words[11] = if once() { 1.0f32 } else { 0.0 }.to_bits();
    words[12] = u32::from(chroma_scrub()) | u32::from(sky_now()) << 1 | room_now().word();
    words[LEAST] = least.to_bits();
    words[38] = u32::from(!crate::rt::on());
    let hybrid = pass.hybrid.as_ref().filter(|_| !crate::rt::on());
    if !crate::rt::on() && matches!(role, Role::Resolve | Role::Radiance) {
        words[14] = u32::from(hybrid.is_some() && role == Role::Resolve && constant == 0.0);
        let camera = if role == Role::Radiance || views.history_depth {
            crate::dlssfg::current_camera()
        } else {
            None
        };
        camera_words(&mut words, views.depth_size, crate::frame::current(), camera);
        if role == Role::Resolve {
            static CAMERA_SAID: std::sync::Once = std::sync::Once::new();
            if words[14] != 0 && words[17] != 0 {
                CAMERA_SAID.call_once(|| tracing::info!("non-RT diffuse: history-aware screen tracer has a usable viewport record"));
            }
        }
    }
    if role == Role::Miss && pass.reflect.is_none() { return false; }
    let perf = pass.perf.as_ref().filter(|_| words[38] != 0 && words[14] == 0 && role == Role::Resolve && constant == 0.0);
    if let Some(fast) = perf {
        static PERF_SAID: std::sync::Once = std::sync::Once::new();
        PERF_SAID.call_once(|| tracing::info!(probes=fast.probes, "optimized diffuse probe resolution enabled"));
    }
    crate::cardzones::own(list, match role {
        Role::Resolve => "layer: ambient diffuse",
        Role::Radiance => "layer: ambient radiance",
        Role::Air | Role::Alpha => "layer: ambient volume",
        Role::Miss => "layer: ambient directional reflection",
    });
    let l = &list.list;
    // SAFETY: an open list with the heap of the views set; the title's
    // program has just used both views, so their textures are in the states
    // these views need; buffers the list keeps.
    unsafe {
        uav_barrier(l);
        l.SetComputeRootSignature(&pass.root);
        l.SetComputeRoot32BitConstants(0, WORDS as u32, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, views.depth);
        l.SetComputeRootDescriptorTable(2, views.image);
        l.SetComputeRootUnorderedAccessView(3, pass.cells.GetGPUVirtualAddress());
        l.SetComputeRootUnorderedAccessView(4, pass.points.GetGPUVirtualAddress());
        let run = |pso: &ID3D12PipelineState, x, y, z| {
            l.SetPipelineState(pso);
            l.Dispatch(x, y, z);
            uav_barrier(l);
        };
        match role {
            Role::Radiance => {
                run(pass.world.as_ref().map_or(&pass.keep, |w| &w.keep), 8, 9, 1);
                run(&pass.mean, 1, 1, 1);
                #[cfg(feature = "diagnostics")]
                if sky_asked() {
                    sky_said(list, &pass.cells);
                }
                if let Some(w) = &pass.world { run(&w.update, 1, 1, 1); }
                if let Some(h) = hybrid {
                    if words[17] != 0 {
                        run(&h.link, 40, 23, 1);
                    } else {
                        run(&h.link, 1, 1, 1);
                    }
                }
            }
            Role::Air | Role::Alpha => {
                run(&pass.air, views.size[0].div_ceil(8), views.size[1].div_ceil(8), views.slices.div_ceil(2))
            }
            Role::Resolve => {
                if constant == 0.0 {
                    run(pass.world.as_ref().map_or(&pass.place, |w| &w.place), 8, 9, 1);
                    if let Some(w) = &pass.world { run(&w.update, 1, 1, 1); }
                    if let Some(compact) = &pass.compact { run(compact, 1, 1, 1); }
                    if let Some(fast) = perf {
                        run(&fast.gather, fast.probes.div_ceil(16), (fast.probes * 9 / 16).div_ceil(8), 1);
                    } else if words[38] != 0 { run(&pass.gather, 5, 6, 1); } else { run(&pass.gather, 10, 12, 1); }
                    if let Some(h) = hybrid.filter(|_| words[17] != 0) {
                        run(&h.trace, 10, 6, 1);
                    }
                }
                let spec_used = if constant == 0.0 && words[38] != 0 {
                    if let (Some(sr), Some(sp)) = (&pass.spec_raise, views.spec_probes) {
                        static SPEC_SAID: std::sync::Once = std::sync::Once::new();
                        SPEC_SAID.call_once(|| {
                            tracing::info!(
                                cap = spec_probe_cap(),
                                size = ?views.size,
                                "screen-probe specular GI cap enabled (LARP_AMBIENT_SPEC_PROBE_CAP)"
                            );
                        });
                        l.SetComputeRootSignature(&sr.root);
                        l.SetComputeRoot32BitConstants(0, WORDS as u32, words.as_ptr().cast(), 0);
                        l.SetComputeRootDescriptorTable(1, views.depth);
                        l.SetComputeRootDescriptorTable(2, views.image);
                        l.SetComputeRootUnorderedAccessView(3, pass.cells.GetGPUVirtualAddress());
                        l.SetComputeRootUnorderedAccessView(4, pass.points.GetGPUVirtualAddress());
                        l.SetComputeRootDescriptorTable(5, sp.spec_packed);
                        l.SetComputeRootDescriptorTable(6, sp.spec_trans);
                        l.SetComputeRootDescriptorTable(7, sp.spec_always);
                        run(&sr.raise, views.size[0].div_ceil(8), views.size[1].div_ceil(8), 1);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if !spec_used {
                    run(perf.map_or(&pass.raise, |p| &p.raise), views.size[0].div_ceil(8), views.size[1].div_ceil(8), 1);
                }
                if let Some(h) = hybrid {
                    if spec_used {
                        l.SetComputeRootSignature(&pass.root);
                        l.SetComputeRoot32BitConstants(0, WORDS as u32, words.as_ptr().cast(), 0);
                        l.SetComputeRootDescriptorTable(1, views.depth);
                        l.SetComputeRootDescriptorTable(2, views.image);
                        l.SetComputeRootUnorderedAccessView(3, pass.cells.GetGPUVirtualAddress());
                        l.SetComputeRootUnorderedAccessView(4, pass.points.GetGPUVirtualAddress());
                    }
                    if words[17] != 0 {
                        run(&h.snapshot, 40, 23, 1);
                    } else {
                        run(&h.snapshot, 1, 1, 1);
                    }
                }
            }
            Role::Miss => {
                // The points afresh, from this frame's depth: the diffuse
                // stand-in makes them later in the frame.
                run(&pass.place, 8, 9, 1);
                if let Some(compact) = &pass.compact { run(compact, 1, 1, 1); }
                if words[38] != 0 { run(&pass.gather, 5, 6, 1); } else { run(&pass.gather, 10, 12, 1); }
                run(pass.reflect.as_ref().unwrap(), views.size[0].div_ceil(8), views.size[1].div_ceil(8), 1);
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every pass compiles: one that did not would take the stand-in away
    /// at the first frame (and the one without a depth, itself alone).
    #[test]
    fn the_passes_compile() {
        let passes = [
            ("KEEP", s!("keep")),
            ("KEEP", s!("mean")),
            ("KEEP\n#define TURN_HOLD\n#define TURN_DIFFUSE", s!("mean")),
            ("RAISE\n#define TURN_HOLD\n#define TURN_DIFFUSE\n#define FAST_RESOLVE\n#define PROBE_Z_CACHE\n#define SPEC_PROBE_CAP\n#define SPEC_CAP_MUL 1.0", s!("raise")),
            ("PLACE", s!("place")),
            ("GATHER", s!("gather")),
            ("PLACE\n#define COHERENT_GATHER", s!("place")),
            ("GATHER\n#define COHERENT_GATHER", s!("gather")),
            ("COMPACT_CELLS", s!("compact_cells")),
            ("GATHER\n#define COHERENT_GATHER\n#define PROBE_Z_CACHE\n#define PERF_PROBES 48", s!("gather")),
            ("RAISE\n#define PROBE_Z_CACHE\n#define FAST_RESOLVE", s!("raise")),
            ("RAISE\n#define PROBE_Z_CACHE\n#define FAST_RESOLVE\n#define AO_TAPS 4", s!("raise")),
            ("RAISE\n#define PROBE_Z_CACHE\n#define FAST_RESOLVE\n#define AO_TAPS 6", s!("raise")),
            ("RAISE\n#define PROBE_Z_CACHE\n#define FAST_RESOLVE\n#define AO_TAPS 8", s!("raise")),
            ("RAISE\n#define SPEC_PROBE_CAP\n#define SPEC_CAP_MUL 1.0", s!("raise")),
            ("RAISE\n#define PROBE_Z_CACHE\n#define FAST_RESOLVE\n#define AO_TAPS 6\n#define SPEC_PROBE_CAP\n#define SPEC_CAP_MUL 1.0", s!("raise")),
            ("KEEP\n#define WORLD_CACHE", s!("keep")),
            ("PLACE\n#define WORLD_CACHE\n#define COHERENT_GATHER", s!("place")),
            ("WORLD_UPDATE", s!("world_update")),
            ("WORLD_REFLECT", s!("world_reflect")),
            ("BOUND\n#define WORLD_BOUND", s!("bound_light")),
            ("SNAPSHOT", s!("snapshot")),
            ("LINK_HISTORY", s!("link_history")),
            ("TRACE_DIFFUSE", s!("trace_diffuse")),
            ("RAISE", s!("raise")),
            ("RAISE", s!("raise_without_depth")),
            ("AIR", s!("clear_air")),
            ("AIR\n#define AIR_ROOM", s!("clear_air")),
            ("REFLECT", s!("reflect_light")),
            ("BOUND", s!("bound_light")),
            ("KEEP\n#define SKY", s!("mean")),
            ("KEEP\n#define SKY\n#define TURN_HOLD\n#define TURN_DIFFUSE", s!("mean")),
            ("RAISE\n#define SKY\n#define PROBE_Z_CACHE\n#define FAST_RESOLVE\n#define AO_TAPS 6\n#define SPEC_PROBE_CAP\n#define SPEC_CAP_MUL 1.0", s!("raise")),
            ("BOUND\n#define SKY", s!("bound_light")),
            ("KEEP\n#define SKY\n#define ROOM_LIGHT", s!("mean")),
            ("KEEP\n#define SKY\n#define ROOM_LIGHT\n#define TURN_HOLD\n#define TURN_DIFFUSE", s!("mean")),
            ("RAISE\n#define SKY\n#define ROOM_LIGHT\n#define PROBE_Z_CACHE\n#define FAST_RESOLVE\n#define AO_TAPS 6\n#define SPEC_PROBE_CAP\n#define SPEC_CAP_MUL 1.0", s!("raise")),
        ];
        for (part, entry) in passes {
            let code = crate::host::compile(&format!("#define {part}\n#define FLOOR 0.55\n{SOURCE}"), entry, s!("cs_5_1"));
            assert!(code.is_ok(), "{part}: {:?}", code.err());
        }
    }

    #[test]
    fn history_camera_words_reject_bad_views_and_keep_frame_tags() {
        let camera = crate::dlssfg::Camera {
            matrix: [[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[2.0,3.0,4.0,1.0]],
            near: 0.1,
            far: 1000.0,
            fov_degrees: 60.0,
            aspect: 16.0/9.0,
        };
        let mut words = [0u32; WORDS];
        camera_words(&mut words, [1920,1080], 0x1_0000_0002, Some(camera));
        assert_eq!(&words[15..18], &[2,1,1]);
        assert_eq!(f32::from_bits(words[30]), -1.0);
        assert_eq!(f32::from_bits(words[32]), 2.0);
        assert_eq!(f32::from_bits(words[36]), 1000.0);
        camera_words(&mut words, [1024,1024], 3, Some(camera));
        assert_eq!(words[17], 0);
        camera_words(&mut words, [1920,1080], 3, Some(crate::dlssfg::Camera { near: f32::NAN, ..camera }));
        assert_eq!(words[17], 0);
        camera_words(&mut words, [1920,1080], 0, Some(camera));
        assert_eq!(words[17], 0);
        camera_words(&mut words, [1920,1080], 4, None);
        assert_eq!(words[17], 0);
    }

    /// In dark interiors or menus, the near air cap must not exceed the local
    /// surface light seen in that direction, avoiding milky haze (#1395): the
    /// sum `clear_air` makes with AIR_ROOM, on numbers. (dheerajc8073's test.)
    #[test]
    fn clear_air_cap_bounds_dark_interiors() {
        let luma = [0.2126f32, 0.7152, 0.0722];
        let dot_luma = |rgb: [f32; 3]| rgb[0] * luma[0] + rgb[1] * luma[1] + rgb[2] * luma[2];

        // A screen mean raised by a white menu or a distant lamp, the camera
        // on a dark interior wall.
        let cells_luma = dot_luma([0.8, 0.8, 0.8]);
        let seen_luma = dot_luma([0.01, 0.01, 0.01]);
        let room = cells_luma.min(seen_luma);
        let air = 1.5f32;

        // Near slices (far = 0): bounded by the wall, not the menu.
        let cap_near = air * (room + (seen_luma - room) * 0.0);
        let cap_far = air * (room + (seen_luma - room) * 1.0);
        assert!((cap_near - air * seen_luma).abs() < 1e-6);
        assert!((cap_far - air * seen_luma).abs() < 1e-6);
        assert!(cap_near < 0.02, "cap_near {cap_near} should not blow out to menu level");

        // A dark room, looking towards a bright window.
        let r_luma = dot_luma([0.03, 0.03, 0.03]);
        let w_luma = dot_luma([2.0, 2.0, 2.0]);
        let room_win = r_luma.min(w_luma);
        let cap_room_near = air * (room_win + (w_luma - room_win) * 0.0);
        let cap_room_far = air * (room_win + (w_luma - room_win) * 1.0);
        assert!((cap_room_near - air * r_luma).abs() < 1e-6);
        assert!((cap_room_far - air * w_luma).abs() < 1e-6);
        assert!(cap_room_near < cap_room_far);
    }

    #[test]
    fn neutral_probe_settings_and_image_scope() {
        for value in ["", "0", "off", "-1", "nan", "inf", "constant:0.3"] {
            assert_eq!(parse_neutral(value), None, "{value}");
        }
        assert_eq!(parse_neutral(" 0.3 "), Some(0.3));
        assert_eq!(parse_neutral("100"), Some(2.0));
        assert!(neutral_uav(None));
        let mut view = [0u32; 10];
        view[0] = 42;
        view[1] = 4;
        assert!(neutral_uav(Some(&view)));
        for (word, value) in [(0, 26), (1, 5), (4, 1), (5, 1)] {
            let mut invalid = view;
            invalid[word] = value;
            assert!(!neutral_uav(Some(&invalid)));
        }
        let image = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_UINT,
            Width: 1280, Height: 720, DepthOrArraySize: 1,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        assert!(neutral_image(Role::Resolve, &image));
        for role in [Role::Radiance, Role::Air, Role::Miss] {
            assert!(!neutral_image(role, &image));
        }
        for bad in [
            D3D12_RESOURCE_DESC { Width: 0, ..image },
            D3D12_RESOURCE_DESC { DepthOrArraySize: 2, ..image },
            D3D12_RESOURCE_DESC { Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R11G11B10_FLOAT, ..image },
            D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D, ..image },
        ] {
            assert!(!neutral_image(Role::Resolve, &bad));
        }
    }


    #[test]
    fn spec_probe_cap_settings_and_view_validation() {
        for off in ["", "0", "off", "false", "-1", "nan", "inf"] {
            assert_eq!(parse_spec_probe_cap(off), 0.0, "{off}");
        }
        assert_eq!(parse_spec_probe_cap("1.0"), 1.0);
        assert_eq!(parse_spec_probe_cap(" 0.85 "), 0.85);
        assert_eq!(parse_spec_probe_cap("10.0"), 4.0);
        for fmt in [42u32, 26u32] {
            assert!(spec_output_view_valid(fmt, 3, fmt, 1104, 624, 1, 1, None));
            assert!(!spec_output_view_valid(fmt, 4, fmt, 1104, 624, 1, 1, None));
            assert!(!spec_output_view_valid(fmt, 3, fmt, 1104, 624, 2, 1, None));
            assert!(!spec_output_view_valid(fmt, 3, 28, 1104, 624, 1, 1, None));
            let mut v = [0u32; 10];
            v[0] = fmt;
            v[1] = 4;
            assert!(spec_output_view_valid(fmt, 3, fmt, 1104, 624, 1, 1, Some(v)));
            v[2] = 1;
            assert!(!spec_output_view_valid(fmt, 3, fmt, 1104, 624, 1, 1, Some(v)));
        }
    }

    #[test]
    fn v100_ambient_pipeline_test() {
        if host().is_none() {
            eprintln!("no host GPU; skipping hardware-only ambient pipeline test");
            return;
        }
        assert!(build().is_some(), "ambient fallback full Pass must compile on host GPU");
        assert_eq!(role(b"xxxxCS_ScreenProbes_TemporalResolve.pdb"), Some(Role::Resolve));
        assert_eq!(role(b"xxxxCS_CacheScreenSpaceRadiance.pdb"), Some(Role::Radiance));
        assert_eq!(role(b"xxxxCS_AccumulateLocalLightInscatteringVolume.pdb"), Some(Role::Air));
    }

    #[test]
    fn sky_setting() {
        for off in ["0", " Off ", "no", "false"] {
            assert_eq!(parse_sky(off), Sky::Off, "{off}");
        }
        for on in ["", " 1 ", "@file"] {
            assert_eq!(parse_sky(on), Sky::On, "{on}");
        }
        assert_eq!(parse_sky("tour"), Sky::Tour);
    }

    /// The passes `mean`, `raise` and `bound_light` run on WARP on a made-up view.
    mod sky_on_warp {
        use super::super::*;
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows::Win32::Graphics::Dxgi::Common::*;
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4};
        use windows::core::{Interface, PCSTR};

        const W: u32 = 64;
        const H: u32 = 36;
        const N: usize = CELLS as usize;
        const MEAN: usize = N;
        const PLACES: usize = N + 1;
        const SKY: usize = CELL_BYTES as usize / 16 - 4;
        const READY: usize = 160 * 90 * 3;

        /// One test at a time: every one gets the process's one WARP device, and the
        /// software driver went down (`d3d10warp.dll`, 0xc0000005) with two at work on it.
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        /// After the end of each buffer, to see that no pass writes there.
        const PAST: usize = 64;
        const MARK: [f32; 4] = [-7.0, 11.0, -13.0, 17.0];

        struct Card {
            _turn: std::sync::MutexGuard<'static, ()>,
            device: ID3D12Device,
            queue: ID3D12CommandQueue,
            fence: ID3D12Fence,
            sent: std::cell::Cell<u64>,
        }

        impl Card {
            fn new() -> Self {
                let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
                // SAFETY: plain creations on the software adapter.
                unsafe {
                    let adapter: IDXGIAdapter = CreateDXGIFactory1::<IDXGIFactory4>().unwrap().EnumWarpAdapter().unwrap();
                    let mut device: Option<ID3D12Device> = None;
                    D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
                    let device = device.unwrap();
                    let queue = device
                        .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                        .unwrap();
                    let fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
                    Self { _turn: turn, device, queue, fence, sent: Default::default() }
                }
            }

            fn resource(&self, kind: D3D12_HEAP_TYPE, desc: &D3D12_RESOURCE_DESC, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
                let heap = D3D12_HEAP_PROPERTIES { Type: kind, CreationNodeMask: 1, VisibleNodeMask: 1, ..Default::default() };
                let mut made: Option<ID3D12Resource> = None;
                // SAFETY: a plain creation.
                unsafe { self.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut made).unwrap() };
                made.unwrap()
            }

            fn buffer(&self, kind: D3D12_HEAP_TYPE, bytes: u64, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
                let flags = if kind == D3D12_HEAP_TYPE_DEFAULT { D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS } else { D3D12_RESOURCE_FLAG_NONE };
                self.resource(kind, &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: bytes, Height: 1, DepthOrArraySize: 1, MipLevels: 1,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, Flags: flags,
                    ..Default::default()
                }, state)
            }

            fn upload<T: Copy>(&self, data: &[T]) -> ID3D12Resource {
                let bytes = std::mem::size_of_val(data);
                let made = self.buffer(D3D12_HEAP_TYPE_UPLOAD, bytes as u64, D3D12_RESOURCE_STATE_GENERIC_READ);
                let mut at = std::ptr::null_mut();
                // SAFETY: the buffer is as long as the data.
                unsafe {
                    made.Map(0, None, Some(&mut at)).unwrap();
                    std::ptr::copy_nonoverlapping(data.as_ptr().cast::<u8>(), at.cast::<u8>(), bytes);
                    made.Unmap(0, None);
                }
                made
            }

            /// Records, sends and waits.
            fn run(&self, record: impl FnOnce(&ID3D12GraphicsCommandList)) {
                // SAFETY: everything recorded lives until the wait ends.
                unsafe {
                    let alloc: ID3D12CommandAllocator = self.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
                    let list: ID3D12GraphicsCommandList =
                        self.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).unwrap();
                    record(&list);
                    list.Close().unwrap();
                    self.queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
                    let want = self.sent.get() + 1;
                    self.sent.set(want);
                    self.queue.Signal(&self.fence, want).unwrap();
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
                    while self.fence.GetCompletedValue() < want {
                        assert!(std::time::Instant::now() < deadline);
                        std::thread::yield_now();
                    }
                    self.device.GetDeviceRemovedReason().unwrap();
                }
            }

            fn read<T: Copy>(&self, from: &ID3D12Resource, count: usize) -> Vec<T> {
                let bytes = (count * size_of::<T>()) as u64;
                let back = self.buffer(D3D12_HEAP_TYPE_READBACK, bytes, D3D12_RESOURCE_STATE_COPY_DEST);
                // SAFETY: both hold `bytes`.
                self.run(|l| unsafe { l.CopyBufferRegion(&back, 0, from, 0, bytes) });
                let mut at = std::ptr::null_mut();
                unsafe {
                    back.Map(0, None, Some(&mut at)).unwrap();
                    let out = std::slice::from_raw_parts(at.cast::<T>(), count).to_vec();
                    back.Unmap(0, None);
                    out
                }
            }

            /// One pass; the image it writes is `texel` everywhere, and its middle texel after is given back.
            fn pass(&self, defs: &str, entry: PCSTR, groups: [u32; 2], words: &[u32; WORDS], cells: &ID3D12Resource, points: &ID3D12Resource,
                depth: f32, image: DXGI_FORMAT, texel: u32) -> u32 {
                let code = crate::host::compile(&format!("#define {defs}\n#define HOLD 0.45\n#define FLOOR 0.15\n{SOURCE}"), entry, s!("cs_5_1")).unwrap();
                let texture = |format| D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: W.into(), Height: H, DepthOrArraySize: 1, MipLevels: 1, Format: format,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, ..Default::default()
                };
                let z = self.resource(D3D12_HEAP_TYPE_DEFAULT, &texture(DXGI_FORMAT_R32_FLOAT), D3D12_RESOURCE_STATE_COPY_DEST);
                let out = self.resource(D3D12_HEAP_TYPE_DEFAULT, &texture(image), D3D12_RESOURCE_STATE_COPY_DEST);
                // 64 texels of 4 bytes: rows of 256 bytes, as copies want them.
                let (zs, ts) = (self.upload(&vec![depth; (W * H) as usize]), self.upload(&vec![texel; (W * H) as usize]));
                let back = self.buffer(D3D12_HEAP_TYPE_DEFAULT, u64::from(W * H * 4), D3D12_RESOURCE_STATE_COMMON);
                let whole = |r: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::ManuallyDrop::new(Some(r.clone())), Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                };
                let rows = |r: &ID3D12Resource, format| D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::ManuallyDrop::new(Some(r.clone())), Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: format, Width: W, Height: H, Depth: 1, RowPitch: W * 4 },
                    } },
                };
                // SAFETY: as the title's own use of these passes; the views are of live textures.
                unsafe {
                    let root: ID3D12RootSignature = self.device.CreateRootSignature(0, &code).unwrap();
                    let pso: ID3D12PipelineState = self.device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                        pRootSignature: std::mem::transmute_copy(&root),
                        CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                        ..Default::default()
                    }).unwrap();
                    let heap: ID3D12DescriptorHeap = self.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                        Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 2, Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, NodeMask: 0,
                    }).unwrap();
                    let step = self.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
                    let (cpu, gpu) = (heap.GetCPUDescriptorHandleForHeapStart(), heap.GetGPUDescriptorHandleForHeapStart());
                    self.device.CreateShaderResourceView(&z, None, cpu);
                    self.device.CreateUnorderedAccessView(&out, None, None, D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + step as usize });
                    self.run(|l| {
                        l.CopyTextureRegion(&whole(&z), 0, 0, 0, &rows(&zs, DXGI_FORMAT_R32_FLOAT), None);
                        l.CopyTextureRegion(&whole(&out), 0, 0, 0, &rows(&ts, image), None);
                        l.ResourceBarrier(&[
                            crate::host::transition(&z, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE),
                            crate::host::transition(&out, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
                        ]);
                        l.SetDescriptorHeaps(&[Some(heap.clone())]);
                        l.SetComputeRootSignature(&root);
                        l.SetPipelineState(&pso);
                        l.SetComputeRoot32BitConstants(0, WORDS as u32, words.as_ptr().cast(), 0);
                        l.SetComputeRootDescriptorTable(1, gpu);
                        l.SetComputeRootDescriptorTable(2, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: gpu.ptr + u64::from(step) });
                        l.SetComputeRootUnorderedAccessView(3, cells.GetGPUVirtualAddress());
                        l.SetComputeRootUnorderedAccessView(4, points.GetGPUVirtualAddress());
                        l.Dispatch(groups[0], groups[1], 1);
                        l.ResourceBarrier(&[crate::host::transition(&out, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                        l.CopyTextureRegion(&rows(&back, image), 0, 0, 0, &whole(&out), None);
                    });
                }
                self.read::<u32>(&back, (W * H) as usize)[(H / 2 * W + W / 2) as usize]
            }
        }

        fn luma_packed(v: u32) -> f32 {
            let scale = 2f32.powi((v >> 27) as i32 - 24);
            0.2126 * (v & 511) as f32 * scale + 0.7152 * (v >> 9 & 511) as f32 * scale + 0.0722 * (v >> 18 & 511) as f32 * scale
        }

        /// A view with `sky` of its rows sky of light 1, all else light 0.05, then the ground alone;
        /// the light left on that ground, the reflection there and the kept state.
        fn walk(card: &Card, sky: u32, wall: f32, steps: f32, gap: u64, wide: u32, lit: u32, with: bool, flag: bool) -> (f32, f32, [f32; 4]) {
            let (light, miss, cells) = walk_from(card, sky, wall, steps, gap, wide, lit, if with { "\n#define SKY" } else { "" }, RoomLight::OFF, flag, None);
            (light, miss, cells[SKY])
        }

        /// As [`walk`], the sky's light set to `light` once the first view is over.
        fn walk_from(card: &Card, sky: u32, wall: f32, steps: f32, gap: u64, wide: u32, lit: u32, def: &str, room: RoomLight, flag: bool, light: Option<f32>) -> (f32, f32, Vec<[f32; 4]>) {
            let (mut cells, mut points) = (vec![[0f32; 4]; CELL_BYTES as usize / 16], vec![[0f32; 4]; READY + 1]);
            for (i, p) in points[..48 * 27 * 3].iter_mut().enumerate() {
                p[3] = 0.05;
                let _ = i;
            }
            points[READY] = [1.0, 48.0, 27.0, 0.0];
            let whole = (cells.len(), points.len());
            cells.resize(whole.0 + PAST, MARK);
            points.resize(whole.1 + PAST, MARK);
            let mut words = [0u32; WORDS];
            for (at, v) in [(0, 0.72f32), (2, 0.0), (3, 0.6), (4, 0.1), (5, 0.45), (8, 0.04), (9, 4.0), (10, 1.0), (13, 1.0)] {
                words[at] = v.to_bits();
            }
            words[6] = W;
            words[7] = H;
            words[12] = u32::from(flag) << 1 | if def.contains("ROOM_LIGHT") { room.word() } else { 0 };
            words[38] = 1;
            let camera = |down: bool, x: f32| crate::dlssfg::Camera {
                // Rows right, up, back: level along y, or straight down.
                matrix: if down {
                    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 2.0, 1.0]]
                } else {
                    [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [x, 0.0, 2.0, 1.0]]
                },
                near: 0.1, far: 1000.0, fov_degrees: 48.5, aspect: 16.0 / 9.0,
            };
            let buffer = |data: &[[f32; 4]]| {
                let from = card.upload(data);
                let to = card.buffer(D3D12_HEAP_TYPE_DEFAULT, (data.len() * 16) as u64, D3D12_RESOURCE_STATE_COMMON);
                card.run(|l| unsafe { l.CopyBufferRegion(&to, 0, &from, 0, (data.len() * 16) as u64) });
                to
            };
            for frame in 1..=if wide + lit == 0 { 2u64 } else { 9 } {
                let down = frame >= 2;
                for i in 0..N {
                    let (x, y) = (i as u32 % W, i as u32 / W);
                    let is_sky = !down && y < sky;
                    let z = if is_sky { 1000.0 } else if down { if y < wide { 60.0 } else { 5.0 } } else { wall };
                    let ndc = [(x as f32 + 0.5) / 32.0 - 1.0, (y as f32 + 0.5) / 18.0 - 1.0];
                    cells[i] = [if is_sky { 1.0 } else if down && y < lit { 3.0 } else { 0.05 }; 4];
                    cells[PLACES + i] = [ndc[0] * 0.45 * 16.0 / 9.0 * z, -ndc[1] * 0.45 * z, z, z * z];
                }
                camera_words(&mut words, [1664, 936], if down { frame + gap } else { frame }, Some(camera(down, if down { steps } else { 0.0 })));
                assert_eq!(words[17], 1);
                words[39] = frame as u32 * if wide + lit == 0 { 33 } else { 400 };
                let (c, p) = (buffer(&cells), buffer(&points));
                card.pass(&format!("KEEP{def}"), s!("mean"), [1, 1], &words, &c, &p, 0.02, DXGI_FORMAT_R32_UINT, 0);
                cells = card.read(&c, cells.len());
                assert!(cells[MEAN][3] == 1.0);
                if let (1, Some(light)) = (frame, light) {
                    cells[SKY][1] = light;
                }
            }
            let (c, p) = (buffer(&cells), buffer(&points));
            // 0.6 grey in the title's packed form: 307 * 2^-9, exponent 15.
            let left = if wall > 12.0 { 0 } else { 307 | 307 << 9 | 307 << 18 | 15 << 27 };
            let light = card.pass(&format!("RAISE{def}\n#define AO_TAPS 6"), s!("raise"), [8, 5], &words, &c, &p, 0.02, DXGI_FORMAT_R32_UINT, left);
            words[0] = 0.75f32.to_bits();
            // 0.5 in each channel of R11G11B10_FLOAT.
            let half = 14 << 6 | (14 << 6) << 11 | (14 << 5) << 22;
            let miss = card.pass(&format!("BOUND{def}"), s!("bound_light"), [8, 5], &words, &c, &p, 0.02, DXGI_FORMAT_R11G11B10_FLOAT, half);
            let (after, after_points) = (card.read::<[f32; 4]>(&c, cells.len()), card.read::<[f32; 4]>(&p, points.len()));
            assert!(after[whole.0..].iter().chain(&after_points[whole.1..]).all(|v| *v == MARK), "written past the end");
            let green = miss >> 11 & 0x7ff;
            let miss = if green == 0 { 0.0 } else { (1.0 + (green & 63) as f32 / 64.0) * 2f32.powi((green >> 6) as i32 - 15) };
            (luma_packed(light), miss, cells)
        }

        /// The kept light of the sky, `light` before, after nine views down with `lit` rows of
        /// 32 by 18 in full sun (light 3).
        fn dimly(card: &Card, lit: u32, light: f32) -> f32 {
            walk_from(card, 3, 5.0, 0.0, 0, 0, lit, "\n#define SKY", RoomLight::OFF, true, Some(light)).2[SKY][1]
        }

        #[test]
        fn the_rooms_light_is_read_and_packed() {
            assert_eq!(RoomLight::read("1\r\n"), Some(RoomLight::USUAL));
            assert_eq!(RoomLight::read(" 0 "), Some(RoomLight::OFF));
            assert_eq!(RoomLight::read("0.5 2 6"), Some(RoomLight { share: 0.5, knee: 2.0, seconds: 6.0 }));
            assert!(["", "0.5", "1 2", "a b c", "1 2 3 4", "-1 2 3"].iter().all(|t| RoomLight::read(t).is_none()));
            assert_eq!(RoomLight::USUAL.word(), 64 << 8 | 96 << 16 | 166 << 24);
            assert_eq!(RoomLight::OFF.word() >> 24, 0);
        }

        #[test]
        fn a_room_keeps_its_own_light() {
            let card = Card::new();
            let luma = |c: [f32; 4]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            // Nine views down over 3.2 s, `lit` rows of the 36 in full sun.
            let see_with = |sky: u32, lit: u32, room: bool, light: RoomLight| {
                let def = if room { "\n#define SKY\n#define ROOM_LIGHT" } else { "\n#define SKY" };
                let (light, miss, cells) = walk_from(&card, sky, 5.0, 0.0, 0, 0, lit, def, light, true, None);
                (light, miss, luma(cells[MEAN]), luma(cells[SKY + 3]), cells[SKY][0])
            };
            let see = |sky, lit, room| see_with(sky, lit, room, RoomLight { knee: 0.5, seconds: 8.0, ..RoomLight::USUAL });
            // As set for the game the room is not darker than its own mean by much.
            let usual = see_with(3, 6, true, RoomLight::USUAL);
            assert!(usual.3 > 0.45 * usual.2 && usual.3 < usual.2, "{usual:?}");
            // Put out in the run: as without it.
            let out_now = see_with(3, 6, true, RoomLight::OFF);
            assert_eq!((out_now.0, out_now.1), { let old = see(3, 6, false); (old.0, old.1) });
            let (plain, patch) = (see(3, 1, true), see(3, 6, true));
            let (plain_old, patch_old) = (see(3, 1, false), see(3, 6, false));
            println!("room {plain:?}, with a patch {patch:?}; as before {plain_old:?}, {patch_old:?}");
            // The patch moves the room's own light far less than the plain mean.
            let grown = |a: f32, b: f32| b / a - 1.0;
            assert!(grown(plain.3, patch.3) < 0.5 * grown(plain.2, patch.2), "{patch:?} {plain:?}");
            // And so the light left on a surface.
            assert!(grown(plain.0, patch.0) < 0.6 * grown(plain_old.0, patch_old.0), "{patch:?} {plain:?}");
            assert!(patch.3 > 0.0 && patch.3 < 0.25, "{patch:?}");
            // Nothing of it without the switch, and nothing outdoors with it.
            assert_eq!((plain_old.3, patch_old.3), (0.0, 0.0));
            let (out, out_old) = (see(18, 1, true), see(18, 1, false));
            assert!(out.4 > 0.8, "{out:?}");
            assert_eq!((out.0, out.1), (out_old.0, out_old.1));
        }

        /// The number of the frame read 2 apart (or the same twice) is no frame left out: the
        /// room's light goes on as it was, and is made anew only past the frames allowed.
        #[test]
        fn a_number_read_apart_forgets_no_room() {
            let card = Card::new();
            let mean = |gap: u64| {
                let def = "\n#define SKY\n#define ROOM_LIGHT";
                let (light, _, cells) = walk_from(&card, 6, 5.0, 0.0, gap, 0, 0, def, RoomLight::USUAL, true, None);
                (light, cells[MEAN], cells[SKY + 3])
            };
            let (next, two, eight, far) = (mean(0), mean(1), mean(7), mean(8));
            println!("next {next:?}, two apart {two:?}, eight {eight:?}, nine {far:?}");
            assert_eq!(next, two);
            assert_eq!(next, eight);
            assert!(far.1[0] < 0.5 * next.1[0] && far.2[0] < 0.5 * next.2[0], "{far:?} {next:?}");
        }

        #[test]
        fn looking_down_outdoors_keeps_the_sky_and_rooms_stay() {
            let card = Card::new();
            let old = walk(&card, 18, 5.0, 0.0, 0, 0, 0, false, false);
            let new = walk(&card, 18, 5.0, 0.0, 0, 0, 0, true, true);
            let off = walk(&card, 18, 5.0, 0.0, 0, 0, 0, true, false);
            let room_old = walk(&card, 3, 5.0, 0.0, 0, 0, 0, false, false);
            let room = walk(&card, 3, 5.0, 0.0, 0, 0, 0, true, true);
            let walked = walk(&card, 18, 5.0, 90.0, 0, 0, 0, true, true);
            // Trees: as little sky as the room's window, but nothing near above the horizon. The title's own
            // light is nothing there, as seen in the game's shade (22 Dec): the sky's must come alone.
            let trees = walk(&card, 3, 30.0, 0.0, 0, 0, 0, true, true);
            println!("trees {trees:?}");
            // Frames left out between the view of the sky and the ground: no other place.
            let late = walk(&card, 3, 30.0, 0.0, 20, 0, 0, true, true);
            println!("late {late:?}");
            assert!((late.0 - trees.0).abs() < 0.02 && late.2[0] > 0.8, "{late:?}");
            assert!(trees.0 > 2.0 * room.0 && trees.2[0] > 0.8, "{trees:?}");
            println!("outdoors {old:?} -> {new:?}, off {off:?}; room {room_old:?} -> {room:?}; walked 90 m {walked:?}");
            assert!(old.0 < 0.2, "{old:?}");
            assert!(new.0 > 2.0 * old.0 && new.0 <= 0.6, "{new:?}");
            assert!(new.1 > old.1 && new.1 <= 0.5, "{new:?}");
            assert_eq!((off.0, off.1), (old.0, old.1));
            assert_eq!((room.0, room.1), (room_old.0, room_old.1));
            assert!(walked.2[0] < new.2[0] && walked.0 < new.0);
            // Out of a house looking down (22 Dec: the ground black, the skin burnt): the sea far off tells.
            let out = walk(&card, 3, 5.0, 0.0, 0, 9, 0, true, true);
            println!("out of the house {out:?}");
            assert!(out.2[0] > 0.8 && out.0 > 2.0 * room.0, "{out:?}");
            // Straight down nothing is far off: the boards in full sun tell. A window's patch does not.
            let sun = walk(&card, 3, 5.0, 0.0, 0, 0, 20, true, true);
            let patch = walk(&card, 3, 5.0, 0.0, 0, 0, 6, true, true);
            println!("boards in the sun {sun:?}, a patch on the floor {patch:?}");
            assert!(sun.2[0] > 0.8, "{sun:?}");
            assert!(patch.2[0] <= room.2[0] + 0.01, "{patch:?}");
            // The sky's light: raised by the ground in the sun only, to a tenth of it at most.
            let dim = |lit: u32, light: f32| dimly(&card, lit, light);
            let (raised, kept, patch) = (dim(20, 0.1), dim(20, 2.0), dim(6, 0.1));
            println!("the sky's light over the sun {raised}, known brighter {kept}, over a patch {patch}");
            assert!(raised > 0.25 && raised <= 0.3 + 1e-3);
            assert_eq!((kept, patch), (2.0, 0.1));
        }
    }
}
