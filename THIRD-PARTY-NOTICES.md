# Third-Party Notices & Credits / Avisos de Terceros y Créditos

**Vodka NoMesh LowSpec v1.2.0** is an open-source, GPLv3-licensed community fork built for 4–8 GB VRAM GPUs and GPUs without hardware Mesh Shaders (both AMD Radeon RX and NVIDIA GeForce GTX/RTX).

## Upstream Projects

1. **VODKA** (`skuza-oss/vodka`) — GNU General Public License v3.0 (GPL-3.0).
   - Core runtime, official Tauri launcher architecture, UI design, settings/keybind editors, PC Setup, Mods manager, Runtime verifier, and selective `v0.7.2–v0.7.7` improvements backported into `v1.1.0` (VRAM budgeting/slabs, persistent `dstorage` store, AVX2/SSE2 DSP/XMA/Opus SIMD, Photo Mode SDR PNG export, per-stick curves, left-handed mouse support, live WDDM HAGS & per-adapter driver reporting, and AMD startup PSO crash recovery journal).
2. **VODKA NoMesh / `vodka-legacy` / `larp-nomesh-patch`** (`cgz12345/larp-nomesh-patch`, `cgz12345/vodka-legacy`) — GNU General Public License v3.0 (GPL-3.0).
   - Mesh Shader compute emulation (`mesh_emu`), NoMesh shader variants, non-RT ambient GI, Windows AMD RDNA1/NoMesh compatibility base (`v0.8.6`), and selective `v0.8.7–v0.8.8` backports (legacy copy/barrier hardening, terrain reload guard, and `mesh_emu` root binding elision).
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
