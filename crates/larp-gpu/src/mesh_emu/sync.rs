//! The barriers of the emulated mesh batches, legacy or naming the stages they
//! order (`LARP_MESH_EMU_SYNC=precise`).
//!
//! A legacy transition out of `NON_PIXEL_SHADER_RESOURCE` or a null UAV barrier
//! names no stage, so the driver may wait for all the work before it, the raster
//! of the earlier batches too. Precise, the same dependencies are enhanced
//! barriers: our compute passes write the slots, our vertex shader reads
//! `output`, the indirect commands read `indirect`. The idea is LumeGX-RDNA1's
//! `LARP_MESH_RECORDS_SYNC` and Larp-Navi's `LARP_MESH_EMU_SYNC` (GPL-3.0-or-later).
//!
//! Every barrier on a slot buffer goes through here, so one list never mixes the
//! two forms on one buffer. A list leaves its slots visible to compute writes at
//! its close and the next one starts from there ([`form`] of `COMMON`), which
//! orders the lists of one submission as the legacy return to `COMMON` did.

use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::*;

use super::RING;
use crate::host::HostList;

type States = D3D12_RESOURCE_STATES;
type Entry<'a> = Option<(&'a ID3D12Resource, States, States)>;

fn asked(value: Option<&str>) -> bool {
    value.map(str::trim).is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("precise"))
}

/// Whether the barriers name their stages. Not where enhanced barriers are missing.
fn precise() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    !crate::barriers::legacy::enabled()
        && *ON.get_or_init(|| {
            let on = asked(std::env::var("LARP_MESH_EMU_SYNC").ok().as_deref());
            tracing::info!(on, "mesh_emu: barriers that name the stages they order (LARP_MESH_EMU_SYNC=precise)");
            on
        })
}

/// The stages and accesses of a slot buffer's legacy state; `None` for one a slot
/// is never in. `COMMON` is a slot at rest between lists: left to compute writes.
fn form(state: States) -> Option<(D3D12_BARRIER_SYNC, D3D12_BARRIER_ACCESS)> {
    if state == D3D12_RESOURCE_STATE_COMMON {
        return form(D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    }
    let forms = [
        (D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_BARRIER_SYNC_COMPUTE_SHADING, D3D12_BARRIER_ACCESS_UNORDERED_ACCESS),
        // The unpacking vertex shader, and the compute passes that compact or map.
        (
            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            D3D12_BARRIER_SYNC(D3D12_BARRIER_SYNC_VERTEX_SHADING.0 | D3D12_BARRIER_SYNC_COMPUTE_SHADING.0),
            D3D12_BARRIER_ACCESS_SHADER_RESOURCE,
        ),
        (D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT, D3D12_BARRIER_SYNC_EXECUTE_INDIRECT, D3D12_BARRIER_ACCESS_INDIRECT_ARGUMENT),
        (D3D12_RESOURCE_STATE_INDEX_BUFFER, D3D12_BARRIER_SYNC_INDEX_INPUT, D3D12_BARRIER_ACCESS_INDEX_BUFFER),
    ];
    let (mut left, mut sync, mut access) = (state.0, 0, 0);
    for (s, y, a) in forms {
        if left & s.0 != 0 {
            left &= !s.0;
            sync |= y.0;
            access |= a.0;
        }
    }
    (left == 0).then_some((D3D12_BARRIER_SYNC(sync), D3D12_BARRIER_ACCESS(access)))
}

/// The batch's transitions in one call.
pub(super) fn batch(list: &HostList, items: &[Entry<'_>]) {
    if !precise() {
        super::transitions_opt(&list.list, items);
        return;
    }
    let mut barriers = [const { std::mem::MaybeUninit::<D3D12_BUFFER_BARRIER>::uninit() }; RING * 4];
    let mut n = 0usize;
    for &(resource, before, after) in items.iter().flatten() {
        if before == after {
            continue;
        }
        let (Some((sync_before, access_before)), Some((sync_after, access_after))) = (form(before), form(after)) else {
            unreachable!("a mesh slot in state {before:?} or {after:?}");
        };
        barriers[n].write(D3D12_BUFFER_BARRIER {
            SyncBefore: sync_before,
            SyncAfter: sync_after,
            AccessBefore: access_before,
            AccessAfter: access_after,
            // SAFETY: borrowed for the call only; the slots live in `&'static Buffers`.
            pResource: unsafe { std::mem::transmute_copy(resource) },
            Offset: 0,
            Size: u64::MAX,
        });
        n += 1;
    }
    if n == 0 {
        return;
    }
    let group = D3D12_BARRIER_GROUP {
        Type: D3D12_BARRIER_TYPE_BUFFER,
        NumBarriers: n as u32,
        Anonymous: D3D12_BARRIER_GROUP_0 { pBufferBarriers: barriers.as_ptr().cast() },
    };
    // SAFETY: an open list; `barriers[..n]` are initialized and outlive the call.
    unsafe { list.list7.Barrier(&[group]) };
}

/// [`batch`] for the draws recorded on their own and for the list's close.
pub(crate) fn transitions(list: &HostList, items: &[(&ID3D12Resource, States, States)]) {
    if !precise() {
        super::transitions(&list.list, items);
        return;
    }
    for part in items.chunks(RING * 4) {
        let mut entries: [Entry<'_>; RING * 4] = [None; RING * 4];
        for (entry, item) in entries.iter_mut().zip(part) {
            *entry = Some(*item);
        }
        batch(list, &entries[..part.len()]);
    }
}

pub(crate) fn transition(list: &HostList, resource: &ID3D12Resource, before: States, after: States) {
    transitions(list, &[(resource, before, after)]);
}

/// The title's indirect arguments, written by its compute passes or copies and
/// left by its own barriers for indirect commands, before our compute reads them
/// as a shader resource. False when the legacy form is to be recorded instead.
pub(super) fn title_args(list: &HostList) -> bool {
    if !precise() {
        return false;
    }
    let barrier = D3D12_GLOBAL_BARRIER {
        SyncBefore: D3D12_BARRIER_SYNC(
            D3D12_BARRIER_SYNC_COMPUTE_SHADING.0 | D3D12_BARRIER_SYNC_COPY.0 | D3D12_BARRIER_SYNC_EXECUTE_INDIRECT.0,
        ),
        SyncAfter: D3D12_BARRIER_SYNC_COMPUTE_SHADING,
        AccessBefore: D3D12_BARRIER_ACCESS(
            D3D12_BARRIER_ACCESS_UNORDERED_ACCESS.0
                | D3D12_BARRIER_ACCESS_COPY_DEST.0
                | D3D12_BARRIER_ACCESS_INDIRECT_ARGUMENT.0,
        ),
        AccessAfter: D3D12_BARRIER_ACCESS(D3D12_BARRIER_ACCESS_SHADER_RESOURCE.0 | D3D12_BARRIER_ACCESS_UNORDERED_ACCESS.0),
    };
    let group = D3D12_BARRIER_GROUP {
        Type: D3D12_BARRIER_TYPE_GLOBAL,
        NumBarriers: 1,
        Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &barrier },
    };
    // SAFETY: an open list; `barrier` outlives the call.
    unsafe { list.list7.Barrier(&[group]) };
    true
}

/// [`title_args`], or the null UAV barrier it stands in for.
pub(crate) fn wait_title_args(list: &HostList) {
    if !title_args(list) {
        super::uav_barrier_all(&list.list);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precise_only_when_asked() {
        for (value, on) in [(None, false), (Some("0"), false), (Some("legacy"), false), (Some("1"), true), (Some(" Precise "), true)] {
            assert_eq!(asked(value), on, "{value:?}");
        }
    }

    #[test]
    fn every_slot_state_has_its_stages() {
        let rest = form(D3D12_RESOURCE_STATE_COMMON);
        assert_eq!(rest, form(D3D12_RESOURCE_STATE_UNORDERED_ACCESS));
        let (sync, _) = form(D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE).unwrap();
        assert_ne!(sync.0 & D3D12_BARRIER_SYNC_VERTEX_SHADING.0, 0);
        assert_eq!(sync.0 & D3D12_BARRIER_SYNC_PIXEL_SHADING.0, 0);
        let (sync, access) = form(super::super::COMPACT_READ_STATE).unwrap();
        assert_eq!(sync.0, D3D12_BARRIER_SYNC_EXECUTE_INDIRECT.0 | D3D12_BARRIER_SYNC_INDEX_INPUT.0);
        assert_eq!(access.0, D3D12_BARRIER_ACCESS_INDIRECT_ARGUMENT.0 | D3D12_BARRIER_ACCESS_INDEX_BUFFER.0);
        assert_eq!(form(D3D12_RESOURCE_STATE_COPY_DEST), None);
    }
}
