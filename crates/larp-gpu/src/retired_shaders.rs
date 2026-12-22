/// Replacements that shipped broken and are no longer shipped. A launcher
/// update only adds and overwrites files, so their `.dxil` can still be in
/// an installed folder; skipping them by name keeps the translation in use.
/// Take a name out of this list when a fixed replacement comes back.
const RETIRED: &[&str] = &[
    // Issue #16: vertex explosions on palms, plants and ground cover (v0.4.6–v0.4.8).
    "adc5c689b0552cc2.mesh",
    "89a622617919c92a.mesh",
    "a6a6702e5c2a8ba9.mesh",
    "b7a81f5b96f4ca93.mesh",
    // Issue #109 / #123 / #31 / #63 / #80: graphics-stage replacements with NVIDIA #2811
    // constant-row user-data reads or SV_Barycentrics (2d0cace65bc05bb2). The 5 verified
    // pixel replacements (64ea0f34, 6539386a, 43e24028, 43fc2af1, 456f02b5) plus original
    // LowSpec deferred pixel shaders (89069e13, 271a87c5) are gated at runtime in
    // `shader_replace.rs` (`graphics_user_zero_supported`): active on all AMD GPUs and all
    // NVIDIA NoMesh GPUs, and automatically bypassed on NVIDIA native mesh-shader pipelines.
    "2d0cace65bc05bb2.pixel",
    "e732a8b4bea4c0dd.vertex",
    "1d7b30217b395cd8.vertex",
    "23f70fe3863757dc.vertex",
    "25ebc92075b62822.vertex",
    "72c739b61097456d.vertex",
    "f841ad74ec6e7367.mesh",
    "5bd95fdec765c0d6.mesh",
    // #663, #675: the 0.6.0 local light march leaves bright blocks in nightclub fog.
    "6697dff15287e544.compute",
];
