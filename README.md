# VODKA NoMesh LowSpec `v1.0.0`

**Edición optimizada de VODKA NoMesh para GPUs de 4–8 GB VRAM y tarjetas sin Mesh Shaders (AMD Radeon RX y NVIDIA GeForce GTX/RTX)**
*Optimized VODKA NoMesh edition for 4–8 GB VRAM GPUs and GPUs without hardware Mesh Shaders (AMD Radeon RX & NVIDIA GeForce GTX/RTX)*

> Basado en **VODKA NoMesh `v0.8.6`** ([cgz12345/larp-nomesh-patch](https://github.com/cgz12345/larp-nomesh-patch)) y **VODKA** ([skuza-oss/vodka](https://github.com/skuza-oss/vodka)) bajo licencia **GNU GPLv3**.
> **Este repositorio y sus lanzamientos NO contienen archivos del juego, ejecutables del título (`game_scarlett_master.exe`), partidas guardadas ni cachés de shaders.**

---

## Español — Guía rápida y características

### ¿Qué mejora LowSpec `v1.0.0`?
Probado y medido a fondo en hardware real de **6 GB VRAM sin Mesh Shaders ni Ray Tracing** (AMD Radeon RX 5600 XT 6 GB + Intel i5-10400F + 16 GB RAM + ReBAR):

| Escenario (RX 5600 XT 6 GB, 1664×936, XeSS Calidad, FG OFF) | VODKA NoMesh 0.8.6 base | **LowSpec `v1.0.0`** | Mejora |
| :--- | :---: | :---: | :---: |
| Ciudad densa (`6000–7499` frames) | 18.51 FPS | **21.46 FPS** | **+2.95 FPS (`−7.44 ms`)** |
| Ciudad media (`4500–5999` frames) | 19.86 FPS | **23.00 FPS** | **+3.14 FPS** |
| Zonas abiertas / carretera | ~23–25 FPS | **25–29 FPS** | **+3–4 FPS** |
| Tirones `>200 ms` (con ReBAR activo) | Frecuentes | **0.00 %** | Fluidez estable |
| Barreras `scoped_barriers` en `mesh_emu` | 1,552 / frame | **243 / frame** | **−84.6 % flushes GPU** |
| Bug de arena/terreno negro cercano (AMD RDNA1) | Presente | **Corregido** | Terreno 100 % limpio |

### Novedades incluidas
- **Motor optimizado (`vodka.exe`) sin pérdida visual:**
  - Deduplicación de barreras UAV en `mesh_emu` (`VODKA_RX_DEDUP_ARGS_BARRIER=1`, elimina el 84.6 % de flushes GPU redundantes).
  - Omisión automática de pases de cómputo de ray tracing muertos en GPUs sin RT (`VODKA_RX_SKIP_DEAD_RT=1`) y BVH mínimo (`VODKA_RX_NO_RT_MINIMAL_BVH=1`).
  - Gestión ajustada de VRAM para 6 GB (aliasing en mosaicos `VODKA_RX_ALIAS_TILED=1`, ranuras de malla `VODKA_RX_MESH_SLOTS=16`, topes de streaming `VODKA_RX_STREAM_LARGE_PCT=62` y copia `VODKA_RX_COPY_CAP_PCT=45`, `LARP_HEAP_DIRECT=1` + `LARP_OBJECT_DIRECT=1` con fallback automático si no hay ReBAR).
  - Corrección del fallo de 0 triángulos en terreno cercano en AMD RDNA1 (`MST_DS_TerrainTransform`) y matemática FP rápida para shaders AMD (`LARP_AMD_FAST_FP=1`).
- **Launcher oficial mejorado (`vodka-launcher.exe` v1.0.0):**
  - Mantiene el **100 % de las funciones oficiales de VODKA**: `Jugar`, `Preparar shaders`, `Configuración del PC`, `Ajustes` (Gráficos, Reescalado y FG `2×/3×/4×`, Controles DualSense y Teclado/Ratón, Juego y rutas, Avanzado + 65 opciones experimentales), `Mods`, `Componentes` (con verificación SHA-256), `Consola`, Palette Studio y 12 idiomas.
  - **4 Perfiles LowSpec en 1 clic** (universales para AMD y NVIDIA): `Equilibrado · 6 GB (Recomendado)`, `Máximo rendimiento`, `Calidad visual (8 GB+)` y `Ultra seguro (4–6 GB)`.
  - **Botón `Restablecer recomendados` (reseteo total):** revierte absolutamente todos los ajustes gráficos, de reescalado, motor LowSpec y las 65 opciones experimentales a la base recomendada **sin tocar jamás tus partidas, rutas, controles ni mods**.
  - **Detector de `Resizable BAR / SAM`** integrado en `Configuración del PC` (AMD y NVIDIA).
  - **`Preparar shaders` sincronizado con `Jugar`** (hereda `LARP_AMD_FAST_FP=1` en AMD) y **Cola de cómputo asíncrono** sin el bloqueo heredado de `LARP_SUBRENDER_WORKERS=8`.

---

### Instalación y primeros pasos

1. **Descarga** `vodka-nomesh-lowspec-v1.0.0-win64.zip` (23.2 MB) desde [Releases](https://github.com/sazory28/vodka-nomesh-lowspec/releases) y extráelo **completo** (incluyendo `shader-replace/`) en una sola carpeta limpia (ej. `C:\VodkaLowSpec\`).
2. **Verifica el SHA-256** (ver tabla abajo). Si aparece el aviso azul de **Windows Defender SmartScreen** (*«Windows protegió su PC»*), es normal en ejecutables open-source sin firma comercial de pago: pulsa **Más información → Ejecutar de todas formas** solo después de comprobar que el hash coincide con `SHA256SUMS.txt`.
3. **Abre `vodka-launcher.exe`** y selecciona la carpeta de tu juego (donde está `game_scarlett_master.exe`). `vodka.exe` se detecta automáticamente.
4. **Revisa `Configuración del PC`:**
   - Deja el **Archivo de paginación de Windows** administrado por el sistema (mínimo 20 GB libres en el disco).
   - Comprueba **Resizable BAR / SAM**: si aparece desactivado, entra a la BIOS de tu placa base y activa **`Above 4G Decoding`** + **`Resizable BAR Support`** (en modo UEFI). En tarjetas de 6 GB VRAM elimina los tirones fuertes de carga.
5. **Ve a `Componentes`** y pulsa **`Instalar recomendados`** (descarga y verifica por SHA-256 `D3D12 Agility SDK`, `SDL3` e `Intel XeSS`).
6. **Pulsa `Preparar shaders`** (abajo a la derecha) antes de jugar por primera vez:
   - Escanea los contenedores del juego (~1–2 min) y compila los shaders DXIL locales. **No cierres el launcher aunque tarde varios minutos**; solo es necesario la primera vez (o al cambiar de driver de GPU).
7. **Elige un perfil LowSpec** (por defecto **`Equilibrado · 6 GB`**) y pulsa **`Jugar`**:
   - En la **primera entrada al mundo**, el juego compila pipelines D3D12 en segundo plano (puede demorar unos minutos y dar tirones breves al entrar a zonas nuevas). A partir de la segunda sesión la carga es mucho más rápida y fluida.
   - **Nota sobre Frame Generation (`2× / 3× / 4×`):** viene desactivado por defecto en 6 GB porque el overhead de memoria suele reducir la fluidez nativa; puedes probarlo libremente desde la pantalla `Jugar` y volver atrás en 1 clic con **`Restablecer recomendados`**.

*(Consulta también el archivo [LEEME-INSTRUCCIONES.txt](LEEME-INSTRUCCIONES.txt) incluido dentro del ZIP.)*

---

### Verificación de integridad (`SHA-256`)

Ejecuta en PowerShell dentro de la carpeta donde descargaste o extrajiste los archivos:

```powershell
Get-FileHash vodka-nomesh-lowspec-v1.0.0-win64.zip, vodka-launcher.exe, vodka.exe -Algorithm SHA256
```

| Archivo | SHA-256 |
| :--- | :--- |
| `vodka-nomesh-lowspec-v1.0.0-win64.zip` | `49088E499B7BE3D54EBEA04A739A80600D20249AAF3C2FFE9EF46FA3AF1BFE8A` |
| `vodka-launcher.exe` (`v1.0.0`) | `A8BCDB33EB118DC27D25050E9ACC9FF422C671510529AD8C11B81E814A6DF12C` |
| `vodka.exe` (`LowSpec Fase 3`) | `04F73944E19868C8B83C0D764AF966130FEB335650E871601A4077FF6A67EBBC` |

Los mismos hashes se publican en [SHA256SUMS.txt](SHA256SUMS.txt).

---

## English — Quick Start & Overview

**VODKA NoMesh LowSpec `v1.0.0`** is a community optimization fork of **VODKA NoMesh `v0.8.6`** tailored for **4–8 GB VRAM** and **non-Mesh-Shader / non-RT GPUs** (both **AMD Radeon RX** and **NVIDIA GeForce GTX/RTX**).

### Key Changes
- **Zero-visual-loss engine optimizations (`vodka.exe`):**
  - `VODKA_RX_DEDUP_ARGS_BARRIER=1`: removes 84.6 % of redundant `mesh_emu` args UAV barriers (`1,552 → 243/frame` on RX 5600 XT).
  - `VODKA_RX_SKIP_DEAD_RT=1` & `VODKA_RX_NO_RT_MINIMAL_BVH=1`: skips no-op RT compute passes and full BVH allocation on non-RT cards (auto-no-op on hardware RT GPUs).
  - 6 GB VRAM budgeting (`VODKA_RX_ALIAS_TILED=1`, `VODKA_RX_MESH_SLOTS=16`, `VODKA_RX_STREAM_LARGE_PCT=62`, `VODKA_RX_COPY_CAP_PCT=45`) + `LARP_HEAP_DIRECT=1` / `LARP_OBJECT_DIRECT=1` (automatically falls back to copy queue when ReBAR is unavailable).
  - Fixes missing near-terrain triangles (black sand/ground bug) on AMD RDNA1.
- **Enhanced official Tauri launcher (`vodka-launcher.exe` v1.0.0):**
  - Keeps 100 % of official VODKA features (`Play`, `Prepare Shaders`, `PC Setup`, `Settings`, `Controls`/DualSense/M&K, `Mods`, SHA-256 `Runtimes`, `Console`, 12 languages).
  - Adds **4 universal 1-click LowSpec presets** + **Full Reset to Recommended** (resets every graphics, upscaling, LowSpec engine, and experimental setting without touching saves, paths, keybinds, or mods).
  - Adds **Resizable BAR / SAM detection** in `PC Setup`, syncs `LARP_AMD_FAST_FP=1` with `Prepare Shaders` on AMD, and fixes `Async Compute Queue` vs `LARP_SUBRENDER_WORKERS`.

### Quick Setup
1. Extract `vodka-nomesh-lowspec-v1.0.0-win64.zip` completely (including `shader-replace/`) into one folder and verify `SHA-256` against `SHA256SUMS.txt` (SmartScreen may warn on unsigned open-source `.exe` files).
2. Run `vodka-launcher.exe`, select your game folder (`game_scarlett_master.exe`), check **PC Setup** (pagefile + BIOS Resizable BAR), and install recommended **Runtimes** (`Agility SDK`, `SDL3`, `Intel XeSS`).
3. Run **Prepare Shaders** once (takes a few minutes), then click **Play**. Expect initial D3D12 pipeline compilation on your first session; subsequent launches are much faster.

---

## Compilar desde el código fuente / Build from Source

Requisitos: Rust (`cargo`), MSVC Build Tools + Windows 10/11 SDK (`dxc.exe`), Node.js (`npm`).

```powershell
# 1. Compilar el motor vodka.exe
cargo build --release -p larp

# 2. Compilar el frontend y tests del launcher
cd launcher
npm install
npm test
npm run build

# 3. Compilar vodka-launcher.exe
cd src-tauri
cargo build --release
```

---

## Licencia y créditos / License & Credits

Distribuido bajo **GNU General Public License v3.0** ([LICENSE](LICENSE)). Consulta [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) para los créditos completos a **VODKA (`skuza`)**, **VODKA NoMesh (`cgz12345`)**, **LARP** y componentes de terceros.
