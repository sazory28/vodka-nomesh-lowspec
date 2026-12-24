# Third-Party Notices & Credits / Avisos de Terceros y Créditos

**Vodka NoMesh LowSpec v1.7.0** is an open-source, GPL-3.0-or-later community fork built for 4–8 GB VRAM GPUs and GPUs without hardware Mesh Shaders (both AMD Radeon RX and NVIDIA GeForce GTX/RTX).

Modificaciones de VODKA NoMesh LowSpec © 2026 sazory28, bajo GPL v3. Si usas este código, conserva este aviso y enlaza el repositorio.

Repository / Repositorio: `https://github.com/sazory28/vodka-nomesh-lowspec` — License: `LICENSE` (GNU General Public License v3.0, GPL-3.0-or-later).

## Upstream Projects (Included in Source / Compiled into `vodka.exe`)

1. **VODKA** (`skuza-oss/vodka`) — GNU General Public License v3.0 or later (GPL-3.0-or-later).
   - Core runtime, official Tauri launcher architecture, UI design, settings/keybind editors, PC Setup, Mods manager, Runtime verifier, selective `v0.7.2–v0.7.7` improvements (`v1.1.0`), and selective `v0.7.8–v0.9.0` backports (`v1.4.0`: `#3040` fast VRAM pressure recovery, `#4932` hair grey-flash fix at 30 FPS, `#4057` local shadow `/9` normalization, native 3-buffer swapchain, `#2566` opt-in Smooth Frame Pacing, `00000000 -> 7952987A` / zero-SCID save recovery, `#4696`/`#3461`/`#4803`/`#4882`/`#1428` stability & memory fixes, `#4972` maximized taskbar clamp, `#4893` invalid settings repair, and `#3862` optional `Walk` key).
   - `v1.5.0`: five pixel shader replacements (`43e24028d4a1faef`, `43fc2af1f70920f1`, `456f02b52910aabc`, `64ea0f3428db6a24`, `6539386abadf88c7`), adjacent command list coalescing (`#4089`), the texture event filter (`#4088`) and the NVIDIA native mesh guard (`#2811`).
2. **VODKA NoMesh / `vodka-legacy` / `larp-nomesh-patch`** (`https://github.com/cgz12345/larp-nomesh-patch`, `https://github.com/cgz12345/vodka-legacy`, branch `vodka-patch`) — GNU General Public License v3.0 or later (`larp/LICENSE` is GPL-3.0; no separate `LICENSE` file at the patch repository root).
   - Mesh Shader compute emulation (`mesh_emu`), NoMesh shader variants, non-RT ambient GI, Windows AMD RDNA1/NoMesh compatibility base (`v0.8.6`), selective `v0.8.7–v0.8.8` backports, and `v1.4.0` GPU compute shaders (`CS_Gather_Classified_17/_1/_16/_0`, `CS_MatMul*`) plus `RUNTIME_ONLY` async texture upload / scoped copy barrier / adaptive indirect split optimizations.
3. **LARP** (`larpcity/larp`) — GNU General Public License v3.0 or later (GPL-3.0-or-later).
   - Original Xbox Scarlett compatibility runtime base (`f2d29fea48a920b608c2e750d25ebfe06e0288c2`).
4. **VIctory** (`Marvisak/VIctory`, plus `avatarmanz/VIctory-7900XTX`, `Belobug/VIctory-Belobug-AMD`, and `lobomfz/VIctory-xmem`) — GNU General Public License v3.0 or later (GPL-3.0-or-later).
   - Original Xbox Series compatibility layer ancestry, range allocator (`#466`), ambient fixes, and barrier/thin-list design references.
5. **CNF-larp** (`roystonfernz21/CNF-larp-GTA-6` and `SASKOMANDO/SAS-CNF-LARP-LAUNCHER`) — the cited code declares GNU General Public License v3.0 (GPL-3.0).
   - Direct source lineage cited by VODKA and hook attribution (`SASKOMANDO`, commit `3c3ed03`, cited as GPL-3.0 in `apps/larp/src/hooks.rs:3135` and `crates/larp-game/src/hooks.rs:1299`).
6. **GIMZZY** (`https://git.gtahub.st/gimzzy/GimzzyLarp`, active) — GNU General Public License v3.0 (GPL-3.0; `LICENSE` verified on `git.gtahub.st`).
   - Long-session type-`0x1a` record-set guard (`apps/larp/src/hooks.rs:945`), audio/MMCSS/MXCSR fixes, `drivercache`, `sendprep`, `placeline`, `cullfirst`, and shader passes cited in `README.md`.

## Additional Ports & Projects Integrated in v1.7.0

7. **Larp-Navi** (`https://github.com/kazin1898/Larp-Navi`) — GNU General Public License v3.0 (GPL-3.0 / GPL-3.0-or-later).
   - `lane_uniform_exec`, `mesh_alloc_counts`, and `lane_copied_reads` (commit `faf0c6e5`); batched fast-mesh dispatch (`mesh_emu.rs`); and the `LARP_MESH_EMU_SYNC` precise barrier design (`mesh_emu/sync.rs`).
8. **LumeGX-RDNA1** (`https://github.com/gabztoo/LumeGX-RDNA1`) — GNU General Public License v3.0 (GPL-3.0 / GPL-3.0-or-later).
   - Recorder thread priority idea (`ranked` v1.0.13 → `LARP_RECORD_PRIORITY=hold`, `placement.rs`; kept in the engine, off by default in `v1.7.0`) and `LARP_MESH_RECORDS_SYNC` barrier idea (`mesh_emu/sync.rs`).
   - Two clustered deferred PBR lighting pixel shaders: `48e74d16cbfa45e3` (`TL_PS_NoDir_PBR_MATERIAL_STANDARD`) and `1cd9bc634417a981` (`TL_PS_PBR_MATERIAL_STANDARD`), together with their shared includes (`tl_pbr_lighting.hlsli`, `tl_pbr_light.hlsli`, `tl_pbr_light_point.hlsli`, `tl_pbr_light_rect.hlsli`, `tl_pbr_light_spot.hlsli`, `tl_pbr_light_tube.hlsli`, `tl_pbr_glint.hlsli`, `tl_pbr_sun.hlsli`) and matching `heap-2097152/` variants.
9. **AURIX RX** (`https://github.com/1Pinex/AURIX-RX`) — GNU General Public License v3.0 (GPL-3.0 / GPL-3.0-or-later).
   - `LARP_DSTORAGE_STEADY` helper-reader design adapted as `VODKA_RX_DSTORAGE_BURST` (`dstorage.rs`).

## Bundled Third-Party Component Notices (Compiled into `vodka.exe`)

See the `licenses/` directory for full license texts:
- `licenses/D3D12MA-LICENSE.txt` — AMD D3D12 Memory Allocator (MIT License)
- `licenses/D3D12MA-NOTICES.txt` — D3D12 Memory Allocator notices
- `licenses/VI-Ultrawide-CREDITS.txt` & `licenses/VI-Ultrawide-LICENSE.txt` — VI-Ultrawide v0.1.9 by `outcome` / Copyright (c) 2026 PicaroDL (`https://github.com/outcome/VI-Ultrawide`, MIT License)
- `licenses/libdeflate-LICENSE.txt` — libdeflate 1.27 (Copyright 2016 Eric Biggers, Copyright 2024 Google LLC, MIT License)
- `licenses/opus-LICENSE.txt` — libopus 1.5.2 (Xiph.Org Foundation and contributors, BSD 3-Clause License)
- `licenses/FidelityFX-SDK-LICENSE.txt` — AMD FidelityFX SDK v2.4.0 shader headers & interpolation HLSL compiled into `vodka.exe` (commit `7539ae8b6568ad29ed78a753404351daf3b5cca7`, MIT License per `Kits/FidelityFX/docs/license.md`)

## Optional Downloaded Runtimes (via Launcher → Components / Runtimes)

The launcher's built-in **Components** tab downloads official Microsoft, SDL, Intel, AMD, NVIDIA, and optional community upscaler runtimes directly from their upstream release hosts and verifies every file against hardcoded SHA-256 checksums (none of these third-party binaries are bundled inside the Vodka NoMesh LowSpec ZIP):
- **Direct3D 12 Agility SDK 1.620.2** (Microsoft) — Microsoft Software License Terms (DirectX); `D3D12/LICENSE.txt` is downloaded alongside `D3D12Core.dll`.
- **SDL3 3.4.20** (`https://github.com/libsdl-org/SDL`) — zlib License (Copyright (C) 1997-2026 Sam Lantinga); `sdl3-license.txt` is downloaded alongside `SDL3.dll`.
- **AMD FidelityFX 2.4.0** (`https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK`, commit `7539ae8b6568ad29ed78a753404351daf3b5cca7`) — MIT License for the three downloaded `signedbin` DLLs (`amd_fidelityfx_loader_dx12.dll`, `amd_fidelityfx_upscaler_dx12.dll`, `amd_fidelityfx_framegeneration_dx12.dll`) as explicitly listed in `Kits/FidelityFX/docs/license.md`.
- **Intel XeSS 3.0.2** (`https://github.com/intel/xess`) — Intel Simplified Software License (Version October 2022, binary-only, no modification/reverse engineering); `LICENSE.txt` is downloaded alongside the DLLs.
- **HelixSR 3.4.1 (`HLX FSR 4.1.2 Full & Lite`)** — optional download directly from [lonewolf0622/HelixSR](https://github.com/lonewolf0622/HelixSR) under the HelixSR Freeware License (closed-source freeware; not bundled in this package; verified by archive and per-file SHA-256); the launcher also saves `LICENSE` and `THIRD_PARTY_NOTICES.md` from tag `v3.4.1` (SHA-256 verified, warning without blocking if unavailable).
- **NVIDIA DLSS 310.9.16 & DLSS Ray Reconstruction 310.9.16** (`https://github.com/NVIDIA/DLSS`, commit `9981c6350dc58c0ce21f024fd65e31e851c31689`) — NVIDIA RTX SDKs License Agreement (proprietary; NVIDIA GPUs only; not bundled in this package); the launcher also saves `LICENSE.txt` from the same commit (SHA-256 verified, warning without blocking if unavailable).
- **NVIDIA Streamline 2.14.16** (`https://github.com/NVIDIA-RTX/Streamline`) — MIT License for the framework/plugins (except `sl_nvperf.*` under NSight Perf SDK License); `nvngx_dlssg.dll` included in the release ZIP remains proprietary under NVIDIA RTX/DLSS terms; the launcher also saves `license.txt`, `3rd-party-licenses.md`, `nvngx_dlss.license.txt`, and `reflex.license.txt` (SHA-256 verified, warning without blocking if unavailable).
- **dlssg_for_sm86 0.4.3-bugfix2** (`https://github.com/sdli1995/dlssg_for_sm86`) — optional download; `THIRD_PARTY_NOTICES.txt` (downloaded with the package) states its C++ source is MIT (note: `LICENSE.md` is absent in the upstream repo at tag `0.4.3-bugfix2` and `main`), while the shipped kernel binaries and NVIDIA DLLs are proprietary and not covered by MIT.
- **Universal MFG-Unlocker 1.7.3** (`https://github.com/dashdogy/MFG-Unlocker`, Copyright (c) 2026 Michael Robles) — MIT License.

## Optional User-Supplied Runtime (Not Bundled, Not Downloaded by Launcher)

- **DittoSR** (`https://github.com/Vancete/DittoSR`) — MIT License (derives from Qualcomm Snapdragon GSR 2, BSD 3-Clause). Not bundled in the ZIP and not downloaded by the launcher; only loaded if the user supplies `dittosr/amd_fidelityfx_dx12.dll` (`LARP_DITTOSR_PATH`).

## Important Legal Notice

This repository and its releases **do NOT contain** any copyrighted game files, game executables (`game_scarlett_master.exe`), game archives (`.rpf` / `.ttpf`), save games, or compiled game shader/pipeline caches. Users must supply their own game files.
