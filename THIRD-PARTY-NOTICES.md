# Third-Party Notices & Credits / Avisos de Terceros y Créditos

**Vodka NoMesh LowSpec v1.0.0** is an open-source, GPLv3-licensed community fork built for 4–8 GB VRAM GPUs and GPUs without hardware Mesh Shaders (both AMD Radeon RX and NVIDIA GeForce GTX/RTX).

## Upstream Projects

1. **VODKA** (`skuza-oss/vodka`) — GNU General Public License v3.0 (GPL-3.0).
   - Core runtime, official Tauri launcher architecture, UI design, settings/keybind editors, PC Setup, Mods manager, and Runtime verifier.
2. **VODKA NoMesh / `larp-nomesh-patch`** (`cgz12345/larp-nomesh-patch`) — GNU General Public License v3.0 (GPL-3.0).
   - Mesh Shader compute emulation (`mesh_emu`), NoMesh shader variants, non-RT ambient GI, and Windows AMD RDNA1/NoMesh compatibility base (`v0.8.6`).
3. **LARP** (`larpcity/larp`) — Original Xbox Scarlett compatibility runtime base.

## Bundled Third-Party Component Notices

See the `licenses/` directory for full license texts:
- `licenses/D3D12MA-LICENSE.txt` — AMD D3D12 Memory Allocator (MIT License)
- `licenses/D3D12MA-NOTICES.txt` — D3D12 Memory Allocator notices
- `licenses/VI-Ultrawide-CREDITS.txt` — Ultrawide support credits

## Optional Downloaded Runtimes (via Launcher → Components / Runtimes)

The launcher's built-in **Components** tab downloads official Microsoft, SDL, Intel, and AMD runtime DLLs directly from upstream hosts and verifies every file against hardcoded SHA-256 checksums:
- Direct3D 12 Agility SDK 1.620.2 (Microsoft)
- SDL3 3.4.20 (libsdl.org)
- Intel XeSS 3.0.2 (Intel)
- AMD FidelityFX FSR / NVIDIA DLSS / Streamline (optional)

## Important Legal Notice

This repository and its releases **do NOT contain** any copyrighted game files, game executables (`game_scarlett_master.exe`), game archives (`.rpf` / `.ttpf`), save games, or compiled game shader/pipeline caches. Users must supply their own game files.
