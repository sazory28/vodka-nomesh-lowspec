# VODKA NoMesh LowSpec `v1.4.1`

**Edición optimizada de VODKA NoMesh para GPUs de 4–8 GB VRAM y tarjetas sin Mesh Shaders (AMD Radeon RX, NVIDIA GeForce GTX/RTX, Intel Arc y APUs UMA)**
*Optimized VODKA NoMesh edition for 4–8 GB VRAM GPUs and GPUs without hardware Mesh Shaders (AMD Radeon RX, NVIDIA GeForce GTX/RTX, Intel Arc & UMA APUs)*

> Basado en **VODKA NoMesh `v0.8.6`** ([cgz12345/larp-nomesh-patch](https://github.com/cgz12345/larp-nomesh-patch)) con backports selectivos de **VODKA `v0.7.2–v0.9.0`** ([skuza-oss/vodka](https://github.com/skuza-oss/vodka)) y **VODKA Legacy** ([cgz12345/vodka-legacy](https://github.com/cgz12345/vodka-legacy)) bajo licencia **GNU GPLv3**.
> **Este repositorio y sus lanzamientos NO contienen archivos del juego, ejecutables del título (`game_scarlett_master.exe`), partidas guardadas, cachés de shaders ni DLLs propietarias de terceros.**

---

## Español — Novedades `v1.4.0`, comparativa real y guía rápida

### Novedades principales de `v1.4.1` / `v1.4.0` (0 % invalidación de caché `VSH2`)

> **Hotfix `v1.4.1`**: corrige el error `Invalid value for Draw distance scale` al pulsar **`Aplicar`**, **`Equilibrado · 6 GB`** o **`Restablecer recomendados`** en el launcher (`draw_scale` ajustado a los pasos reales de `settings.rs`: `80%` en 6 GB y `90%/80%` en 8–12 GB). `vodka.exe` y `shader-replace/` son 100 % idénticos a `v1.4.0` (**0 % rebuild de caché `VSH2`**).

1. **Recuperación rápida de VRAM y texturas nítidas al acelerar (`#3040` + `--stream-budget 3000` + subida asíncrona):**
   - Soluciona el atascamiento en presión de VRAM nivel 3–4 durante conducción rápida en GPUs de 6 GB: la presión ahora **nunca pasa de nivel 2 y vuelve sola a nivel 0**, reduciendo en **77–97 %** los rechazos internos de reubicación (`no_room: 8,671 → 230–1,961`). Carros y peatones cercanos cargan mucho más rápido y se mantienen definidos.
2. **Sombras Extendidas (`keep=3`, cascadas `0+1+2`) + fixes visuales (`#4932` pelo y `#4057` sombras locales):**
   - Nuevo selector **Alcance de sombras** en el launcher (**Extendidas `0+1+2`** recomendado en 6 GB, **Equilibradas `0+1`** para máximo FPS, **Completas** o **Mínimas**): aleja el pop-in cercano de sombras con un coste medio de solo **~0.4 FPS** en la RX 5600 XT.
   - **Parpadeo gris en el pelo a 30 FPS corregido (`#4932` + `2d2073ba`)**: captura las tablas de color del cabello al grabar las listas de comandos.
   - **Sombras locales corregidas (`#4057`, `/9`)**: normaliza correctamente los kernels locales de 9 muestras, compilado sin `float16_t` para compatibilidad universal AMD RDNA1+ y NVIDIA Pascal+.
   - **`Scan1`**: mayor estabilidad de iluminación al girar rápido la cámara.
3. **16 nuevos shaders GPU (Tanda 3A) + mejoras de motor y estabilidad:**
   - **`CS_Gather_Classified_17 / _1 / _16 / _0`** (**2.2×** más rápidos) y familia **`CS_MatMul*`** (**4.4×–17.3×** más rápidos), ampliando el paquete verificado a **`308` archivos / `238` contenedores DXIL** con **`0 %` reconstrucción de caché `VSH2`**.
   - **Triple buffering nativo** (3 buffers de swapchain con `LARP_PRESENT_MAX_INFLIGHT=0` para evitar frenos en 6 GB) + **Smooth Frame Pacing (`#2566`)** opcional desde el launcher.
   - Barreras de copia acotadas (`LARP_RT_SCOPED_BARRIERS=1`), división adaptativa indirecta (`LARP_INDIRECT_ADAPTIVE_SPLIT=1`), prioridad temprana de los 3 LUTs compute al iniciar, pool dinámico de lotes (`#4882`/`#1428`), liberación de recursos fuera del lock principal, fixes de memoria/UMA (`#4696`, `#3461`, `#4803`), **recuperación automática de partidas** (`00000000 → 7952987A` + SCID cero) y tecla opcional de caminata lenta (`Walk = LAlt` / `WalkScale = 0.3` en `bindings.ini`, `#3862`).
4. **Launcher Inteligente `v1.4.0` (`vodka-launcher.exe`, 12 idiomas):**
   - **Autodetección D3D12/DXGI real por PC**: lee fabricante/GPU, presupuesto real DXGI VRAM, APUs **UMA**, soporte nativo de **Mesh Shaders** y **Ray Tracing**, núcleos físicos/lógicos y RAM para ajustar automáticamente el perfil ideal en tarjetas de 4 GB, 6 GB, 8 GB, 12+ GB, AMD RDNA 1–4, NVIDIA GTX/RTX, Intel Arc y portátiles UMA.
   - **"Recomendado para este PC" y "Restablecer recomendados" unificados**: al pulsar restablecer en GPUs AMD/GTX de 6 GB con HelixSR verificado, restaura exactamente **`HLX FSR 4 Full`**, **Sombras Extendidas `0+1+2`**, `1664×936`, texturas `−1`, `80 %/65 %/65 %` y `--stream-budget 3000`.
   - **Nuevos controles y correcciones**: selector **Alcance de sombras**, toggle **Ritmo de fotogramas suave (Frame Pacing)**, ventana maximizada respetando la barra de tareas (`#4972`), reparación automática de configuraciones inválidas (`#4893`) y aislamiento contra DLLs proxy de mods junto al launcher.

#### Comparativa real medida en hardware (`RX 5600 XT 6 GB`)
Probado en **AMD Radeon RX 5600 XT 6 GB + Intel i5-10400F + 16 GB RAM + ReBAR** (`1664×936`, **`HLX FSR 4 Full (4.1.2)` Calidad `1104×624`**, nitidez `0.5`, **FG OFF**, texturas `−1`, distancia `75 %`, multitud/tráfico `65 %`):

| Métrica (RX 5600 XT 6 GB) | `v1.3.0` (`far` `0+1`) | **`v1.4.0` (`Equilibradas 0+1`)** | **`v1.4.0` (`Extendidas 0+1+2`)** |
| :--- | :---: | :---: | :---: |
| **Ciudad muy densa (`7500+ draws`)** | 22.33 FPS | **23.18 FPS (`+0.85`)** | **22.75 FPS** *(con +1 cascada de sombras)* |
| **Frametime `p95`** | 47.34 ms | **45.58 ms (`−1.76 ms`)** | 47.74 ms *(50 % más alcance de sombras)* |
| **Presión VRAM máxima / final (`#3040`)** | Nivel **4** *(atascado en 3–4)* | **Nivel 2 máx. → vuelve a `0`** | **Nivel 2 máx. → vuelve a `0`** |
| **Rechazos `no_room` de reubicación VRAM** | 8,671 | **230 (`−97 %`)** | **1,961 (`−77 %`)** |
| **Reconstrucción de caché `VSH2`** | 0 % | **0 %** | **0 %** |

---

### Integración opcional en 1 clic de `HelixSR 3.4.1 (HLX FSR 4.1.2 Full y Lite)`

[HelixSR](https://github.com/lonewolf0622/HelixSR) ejecuta el modelo de reescalado IA **FSR 4.1.2** mediante cómputo **FP16 nativo** en tarjetas sin soporte oficial de FSR 4 (**AMD RDNA 1 / `RX 5500–5700 XT`, RDNA 2 / `RX 6000` y NVIDIA GTX 10/16**). Los archivos de `HelixSR` **NO** se empaquetan dentro de este ZIP GPLv3: el launcher los descarga en 1 clic desde [lonewolf0622/HelixSR (`v3.4.1`)](https://github.com/lonewolf0622/HelixSR/releases/tag/v3.4.1) con verificación **SHA-256 completa y por archivo**.

1. En **`Jugar`** o **`Ajustes → Reescalado y generación de fotogramas`**, elige **Reescalado: `FSR`** (modo **`Calidad`**, nitidez `0.5`) y en **`Variante FSR`** elige **`HLX FSR 4 Full (4.1.2 · Mejor calidad)`** *(Recomendada)* o **`HLX FSR 4 Lite (Más FPS)`**.
2. Pulsa **`Instalar HelixSR`** (o desde **`Componentes`**). El launcher verifica el SHA-256 y asegura automáticamente `AMD FidelityFX 2.4.0`.
3. Pulsa **`Jugar`**.

---

### Cómo actualizar desde `v1.0.0` – `v1.3.0` sin perder partidas ni caché

> **Importante:** el ZIP de `v1.4.0` **NUNCA** incluye ni sobrescribe tus carpetas **`data/`** (partidas guardadas, fotos del Modo Foto y `settings.ini`), **`cache/`** (shaders y pipelines compilados), **`mods/`**, ni tus archivos **`launcher-config.json`**, **`bindings.ini`** o runtimes ya descargados (`D3D12/`, `xess/`, `fsr/`, `fsr-hlx/`, `dittosr/`, `SDL3.dll`).
> **0 % de invalidación de caché `VSH2`**: **NO necesitas volver a ejecutar `Preparar shaders`**.

#### Paso previo recomendado (respaldo rápido)
1. Cierra por completo GTA 6 y `vodka-launcher.exe`.
2. Por seguridad, haz una copia rápida de tu carpeta **`data\`** (contiene `data\7952987A\saves\`, `data\screenshots\` y `data\7952987A\settings.ini`).

#### Opción A — Actualizar encima de tu carpeta actual *(Recomendada)*
1. Abre tu carpeta existente de `Vodka-NoMesh-LowSpec`.
2. **Borra únicamente la carpeta `shader-replace\`** antigua (para instalar limpios los `308` archivos de `v1.4.0`). **No borres `data\`, `cache\`, `mods\`, `launcher-config.json`, `bindings.ini` ni los runtimes.**
3. Extrae el contenido completo de `vodka-nomesh-lowspec-v1.4.1-win64.zip` dentro de esa misma carpeta y acepta **Reemplazar archivos**.
4. Abre `vodka-launcher.exe`. Si deseas aplicar los nuevos recomendados para tu PC (sombras extendidas `0+1+2`, `--stream-budget 3000`, `HLX FSR 4 Full`), pulsa **`Aplicar`** en **`Recomendado para este PC`** y luego **`Jugar`**.

#### Opción B — Instalar en una carpeta nueva conservando tus datos
1. Extrae `vodka-nomesh-lowspec-v1.4.1-win64.zip` en una carpeta nueva (ej. `C:\VodkaLowSpec-1.4\`).
2. Copia desde tu carpeta anterior **`data\`**, **`cache\`**, **`mods\`**, **`launcher-config.json`** y **`bindings.ini`** (y tus runtimes `D3D12\`, `xess\`, `fsr\`, `fsr-hlx\`, `SDL3.dll` si no deseas descargarlos de nuevo).

---

### Instalación nueva (primera vez)

1. **Descarga** `vodka-nomesh-lowspec-v1.4.1-win64.zip` desde [Releases](https://github.com/sazory28/vodka-nomesh-lowspec/releases) y extráelo **completo** (incluyendo `shader-replace/`) en una carpeta limpia (ej. `C:\VodkaLowSpec\`).
2. **Verifica el `SHA-256`** (ver tabla abajo). Si aparece el aviso de **Windows Defender SmartScreen**, es normal en ejecutables open-source sin firma comercial: pulsa **Más información → Ejecutar de todas formas** solo tras comprobar que el hash coincide con `SHA256SUMS.txt`.
3. **Abre `vodka-launcher.exe`** y selecciona la carpeta del juego (`game_scarlett_master.exe`). `vodka.exe` se detecta automáticamente.
4. **Revisa `Configuración del PC`:** Archivo de paginación administrado por el sistema (20+ GB libres), **Resizable BAR / SAM** activado en BIOS (`Above 4G Decoding` + `Re-Size BAR`), estado en vivo de **HAGS** y versión de driver.
5. **Ve a `Componentes`** y pulsa **`Instalar recomendados`**. Si tu GPU no tiene DLSS ni FSR 4 nativo, puedes instalar **`HelixSR 3.4.1 (HLX FSR 4.1.2)`** en 1 clic.
6. **Pulsa `Preparar shaders`** (solo la primera vez) y luego **`Aplicar`** en **`Recomendado para este PC`** y **`Jugar`**.

*(Consulta también [LEEME-INSTRUCCIONES.txt](LEEME-INSTRUCCIONES.txt) incluido dentro del ZIP.)*

---

### Verificación de integridad (`SHA-256`)

Ejecuta en PowerShell dentro de la carpeta donde extrajiste los archivos:

```powershell
Get-FileHash vodka-nomesh-lowspec-v1.4.1-win64.zip, vodka-launcher.exe, vodka.exe -Algorithm SHA256
```

| Archivo | SHA-256 |
| :--- | :--- |
| `vodka-nomesh-lowspec-v1.4.1-win64.zip` (`23.89 MB`) | `7B0978490957060452D91BE7BB4F66FF994413D6800FC08C8432547B18BC263A` |
| `vodka-launcher.exe` (`v1.4.1`) | `BFB31E3765A08B359D85D41185BF4BD211E90327CA83AE8165F612C20699F634` |
| `vodka.exe` (`LowSpec v1.4.0`, Fat LTO) | `84AF4AC76FF87F4D7216026F15229E5A2C04F68B6E2F7D8E387DFA5DD95D84DF` |

Los mismos hashes se publican en [SHA256SUMS.txt](SHA256SUMS.txt).

---

## English — `v1.4.0` Overview & Safe Upgrade Guide

**VODKA NoMesh LowSpec `v1.4.0`** brings fast VRAM texture recovery (`#3040` + `--stream-budget 3000`), **Extended Shadows (`0+1+2`)**, the **30 FPS hair grey-flash fix (`#4932`)**, **local shadow `/9` normalization (`#4057`)**, **16 new optimized GPU shaders (Tanda 3A)**, native 3-buffer swapchains with opt-in **Smooth Frame Pacing (`#2566`)**, and the **Smart Launcher `v1.4.0`** with real D3D12/DXGI hardware auto-detection — all with **0 % shader cache (`VSH2`) invalidation**.

### What's New in `v1.4.0`
- **Fast VRAM texture recovery (`#3040` + `--stream-budget 3000` + `LARP_TEXTURE_ASYNC_UPLOAD=1`)**: prevents 6 GB cards from getting stuck at pressure level 3–4 while driving fast; pressure now peaks at level 2 and recovers back to level 0 (`−77 % to −97 %` fewer `no_room` VRAM relocations), keeping nearby vehicles and pedestrians sharp.
- **Extended Shadows (`keep=3`, cascades `0+1+2`) + Hair & Local Shadow fixes (`#4932`, `#4057`)**: selectable shadow reach directly in the launcher (**Extended `0+1+2`**, **Balanced `0+1`**, **Full**, or **Minimal**), recording-time hair color table snapshots to eliminate 30 FPS grey hair flashes, and universal `/9` local shadow normalization (no `float16_t` — AMD RDNA1+ & NVIDIA Pascal+ safe).
- **16 new optimized GPU shaders (`308` files / `238` DXIL) + Engine upgrades**: `CS_Gather_Classified_17/_1/_16/_0` (`2.2×` faster), `CS_MatMul*` (`4.4×–17.3×` faster), `LARP_RT_SCOPED_BARRIERS=1`, `LARP_INDIRECT_ADAPTIVE_SPLIT=1`, native 3 back buffers (`LARP_PRESENT_MAX_INFLIGHT=0` default), opt-in Smooth Frame Pacing (`#2566`), early compute LUT startup priority, dynamic batch pool (`#4882`/`#1428`), `Scan1` turn-lighting stability, automatic save recovery (`00000000 → 7952987A` + zero-SCID remap), and optional `Walk` slow-walk key (`#3862`).
- **Smart Launcher `v1.4.0` (12 languages)**: real D3D12/DXGI detection (vendor/GPU, DXGI VRAM budget, UMA APUs, hardware Mesh Shaders & Ray Tracing, physical/logical CPU cores, RAM), unified **"Recommended for this PC" & "Reset recommended"** (automatically restoring **`HLX FSR 4 Full`** + **Extended Shadows `0+1+2`** on 6 GB AMD/GTX GPUs with verified HelixSR), maximized taskbar clamp (`#4972`), automatic invalid-config repair (`#4893`), and mod proxy DLL isolation.

### Safe Upgrade from `v1.0.0` – `v1.3.0` (Keep Saves & Shader Cache)
> The `v1.4.0` ZIP **never** contains or overwrites `data/`, `cache/`, `mods/`, `launcher-config.json`, `bindings.ini`, or downloaded runtimes (`D3D12/`, `xess/`, `fsr/`, `fsr-hlx/`, `SDL3.dll`). **No `Prepare Shaders` rebuild is required (0 % `VSH2` cache invalidation).**

1. Close GTA 6 and `vodka-launcher.exe`, and optionally back up `data/` (`data\7952987A\saves\`).
2. **In-place upgrade (Recommended)**: delete only the old `shader-replace/` folder, extract `vodka-nomesh-lowspec-v1.4.1-win64.zip` over your existing folder, accept replacing files, and open `vodka-launcher.exe`.
3. **Fresh-folder upgrade**: extract into a new folder and copy `data/`, `cache/`, `mods/`, `launcher-config.json`, `bindings.ini` (and your runtime folders) from your previous install.

---

## Compilar desde el código fuente / Build from Source

Requisitos: Rust (`cargo`), MSVC Build Tools + Windows 10/11 SDK (`dxc.exe`), Node.js (`npm`).

```powershell
# 1. Compilar el motor vodka.exe (Fat LTO)
$env:VODKA_BUILD_ID = "lowspec-1.4.0"
$env:CARGO_PROFILE_RELEASE_LTO = "fat"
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

Distribuido bajo **GNU General Public License v3.0** ([LICENSE](LICENSE)). Consulta [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) para los créditos completos a **VODKA (`skuza`)**, **VODKA NoMesh / Legacy (`cgz12345`)**, **LARP**, **HelixSR (`lonewolf0622`)** y componentes de terceros.
