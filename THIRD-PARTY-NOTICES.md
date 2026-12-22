# Third-Party Notices & Credits / Avisos de Terceros y Créditos

**Vodka NoMesh LowSpec v1.5.0** is an open-source, GPLv3-licensed community fork built for 4–8 GB VRAM GPUs and GPUs without hardware Mesh Shaders (both AMD Radeon RX and NVIDIA GeForce GTX/RTX).

## Upstream Projects

1. **VODKA** (`skuza-oss/vodka`) — GNU General Public License v3.0 (GPL-3.0).
   - Core runtime, official Tauri launcher architecture, UI design, settings/keybind editors, PC Setup, Mods manager, Runtime verifier, selective `v0.7.2–v0.7.7` improvements (`v1.1.0`), and selective `v0.7.8–v0.9.0` backports (`v1.4.0`: `#3040` fast VRAM pressure recovery, `#4932` hair grey-flash fix at 30 FPS, `#4057` local shadow `/9` normalization, native 3-buffer swapchain, `#2566` opt-in Smooth Frame Pacing, `00000000 -> 7952987A` / zero-SCID save recovery, `#4696`/`#3461`/`#4803`/`#4882`/`#1428` stability & memory fixes, `#4972` maximized taskbar clamp, `#4893` invalid settings repair, and `#3862` optional `Walk` key).
   - `v1.5.0`: five pixel shader replacements (`43e24028d4a1faef`, `43fc2af1f70920f1`, `456f02b52910aabc`, `64ea0f3428db6a24`, `6539386abadf88c7`), adjacent command list coalescing (`#4089`), the texture event filter (`#4088`) and the NVIDIA native mesh guard (`#2811`).
2. **VODKA NoMesh / `vodka-legacy` / `larp-nomesh-patch`** (`cgz12345/larp-nomesh-patch`, `cgz12345/vodka-legacy`) — GNU General Public License v3.0 (GPL-3.0).
   - Mesh Shader compute emulation (`mesh_emu`), NoMesh shader variants, non-RT ambient GI, Windows AMD RDNA1/NoMesh compatibility base (`v0.8.6`), selective `v0.8.7–v0.8.8` backports, and `v1.4.0` GPU compute shaders (`CS_Gather_Classified_17/_1/_16/_0`, `CS_MatMul*`) plus `RUNTIME_ONLY` async texture upload / scoped copy barrier / adaptive indirect split optimizations.
3. **LARP** (`larpcity/larp`) — Original Xbox Scarlett compatibility runtime base.

## Bundled Third-Party Component Notices

See the `licenses/` directory for full license texts:
- `licenses/D3D12MA-LICENSE.txt` — AMD D3D12 Memory Allocator (MIT License)
- `licenses/D3D12MA-NOTICES.txt` — D3D12 Memory Allocator notices
- `licenses/VI-Ultrawide-CREDITS.txt` — Ultrawide support credits

## Optional Downloaded Runtimes (via Launcher → Components / Runtimes)

The launcher's built-in **Components** tab downloads official Microsoft, SDL, Intel, AMD, and optional community upscaler runtimes directly from their upstream release hosts and verifies every file against hardcoded SHA-256 checksums (none of these third-party binaries are bundled inside the Vodka NoMesh LowSpec ZIP):
- Direct3D 12 Agility SDK 1.620.2 (Microsoft)
- SDL3 3.4.20 (libsdl.org)
- Intel XeSS 3.0.2 (Intel)
- AMD FidelityFX 2.4.0 (AMD, MIT)
- **HelixSR 3.4.1 (`HLX FSR 4.1.2 Full & Lite`)** — optional download directly from [lonewolf0622/HelixSR](https://github.com/lonewolf0622/HelixSR) under the HelixSR Freeware License (not bundled in this package; verified by archive and per-file SHA-256)
- NVIDIA DLSS / Streamline / MFG-Unlocker (optional, for GeForce RTX)

## Important Legal Notice

This repository and its releases **do NOT contain** any copyrighted game files, game executables (`game_scarlett_master.exe`), game archives (`.rpf` / `.ttpf`), save games, or compiled game shader/pipeline caches. Users must supply their own game files.
