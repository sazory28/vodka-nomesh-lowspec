# VODKA NoMesh LowSpec `v1.3.0`

**Edición optimizada de VODKA NoMesh para GPUs de 4–8 GB VRAM y tarjetas sin Mesh Shaders (AMD Radeon RX y NVIDIA GeForce GTX/RTX)**
*Optimized VODKA NoMesh edition for 4–8 GB VRAM GPUs and GPUs without hardware Mesh Shaders (AMD Radeon RX & NVIDIA GeForce GTX/RTX)*

> Basado en **VODKA NoMesh `v0.8.6`** ([cgz12345/larp-nomesh-patch](https://github.com/cgz12345/larp-nomesh-patch)) con backports selectivos de **VODKA `v0.7.2–v0.7.7`** ([skuza-oss/vodka](https://github.com/skuza-oss/vodka)) y **VODKA Legacy `v0.8.7–v0.8.8`** ([cgz12345/vodka-legacy](https://github.com/cgz12345/vodka-legacy)) bajo licencia **GNU GPLv3**.
> **Este repositorio y sus lanzamientos NO contienen archivos del juego, ejecutables del título (`game_scarlett_master.exe`), partidas guardadas, cachés de shaders ni DLLs propietarias de terceros.**

---

## Español — Novedades `v1.3.0`, comparativa real y guía rápida

### Novedades principales de `v1.3.0` (0 % invalidación de caché `VSH2`)

1. **Corrección del personaje blanco/plateado junto a ventanas (GPUs sin RT):**
   - Solucionada la sobreexposición especular fría en piel humana (`SSS`), cabello, ropa y marcos de ventana cuando no hay Ray Tracing por hardware (`SpecRaisePass` automático en `ambient.rs` / `draw.rs`, `LARP_AMBIENT_SPEC_PROBE_CAP=1.0`), sin afectar los reflejos SSR, la textura del mar ni las GPUs con RT.
   - Corregido también `LARP_AMBIENT_AO_TAPS=4` para que el perfil **`Máximo rendimiento`** aplique de verdad 4 taps de oclusión ambiental.
2. **7 nuevos reemplazos de shaders GPU + compilación Fat LTO (`+2.3 a +3.1 FPS` sin pérdida visual):**
   - **`PS_CompositeNMB`** (`6318f669e4f17d65`) y **`CS_ComputeLuminanceBilateralGrid`** (`fd46520032208bed`): menos instrucciones, `0` atomics en LDS y reducción sin conflictos de banco.
   - **`CS_Gather_Classified_2 / _18 / _3 / _19`** (`8bbcbda6008eaa37`, `776d835da5ffa646`, `915ed81ea580a276`, `87df99711607dd60`): niebla y nubes volumétricas aceleradas mediante precarga `groupshared march_k[]` (`141 → 0` lecturas en bucle en `_2`/`_18` y `173 → 30` con `[WaveSize(32)]` en `_3`/`_19`).
   - **`CS_ScreenProbes_ActivateRays` (`39f0e9aeb156a61c`, variante `no-ray` exclusiva sin RT):** reduce un `−88 %` las instrucciones (`11,930 → 1,429`) conservando las sondas y rayos base y limpiando capas inactivas (`VODKA_RX_NO_RAY_EXTRA=0` para desactivar si lo deseas; GPUs con RT intactas).
   - **`vodka.exe` compilado con Fat LTO** y **`vodka-launcher.exe v1.3.0`** actualizado con el manifiesto de `292` archivos / `222` contenedores DXIL.
3. **0 % de reconstrucción de caché de shaders (`VSH2`):**
   - `crates/larp-shader` sigue 100 % idéntico desde `v1.0.0`: si actualizas desde `v1.0.0`, `v1.1.x` o `v1.2.0`, **NO necesitas volver a ejecutar `Preparar shaders`**.

#### Comparativa real medida en hardware (`RX 5600 XT 6 GB`, mismos ajustes)
Probado en **AMD Radeon RX 5600 XT 6 GB + Intel i5-10400F + 16 GB RAM + ReBAR** (`1664×936`, **`HLX FSR 4 Full (4.1.2)` Calidad `1104×624`**, nitidez `0.5`, **FG OFF**, texturas `−1`, distancia `75 %`, multitud/tráfico `65 %`, sombras `far`):

| Escenario (RX 5600 XT 6 GB, mismos ajustes) | `v1.1.0` (XeSS) | `v1.2.0` (`HLX FSR 4 Full`) | **`v1.3.0` (`HLX FSR 4 Full`)** | Mejora `v1.3.0` vs `v1.2.0` |
| :--- | :---: | :---: | :---: | :---: |
| **Zonas abiertas (`3000–4499 draws`)** | 25.93 FPS | 26.84 FPS | **29.13 FPS** *(picos `29.6`)* | **`+2.29 FPS` (`−2.93 ms`)** |
| **Mundo abierto medio (`4500–5999 draws`)** | 23.10 FPS | 23.88 FPS | **27.03 FPS** *(picos `29.6`)* | **`+3.15 FPS` (`−4.88 ms`)** |
| **Ciudad densa (`6000–7499 draws`)** | 21.20 FPS | 22.78 FPS | **25.17 FPS** *(picos `29.2`)* | **`+2.39 FPS` (`−4.18 ms`)** |
| **Ciudad muy densa (`7500–8999 draws`)** | 20.32 FPS | 21.29 FPS | **22.16 FPS** *(picos `25.7`)* | **`+0.88 FPS` (`−1.85 ms`)** |
| **Frametime `p95` / `p99`** | — / `58.94 ms` | `50.42 ms` / `56.64 ms` | **`47.68 ms` / `53.65 ms`** *(récord)* | **`−2.74 ms` / `−2.99 ms`** |
| **`1 % Low` / Tirones `>100 ms` y `>200 ms`** | `11.01` / `0.07 %` / `0.00 %` | `15.42` / `0.02 %` / `0.00 %` | **`17.02 FPS` / `0.00 %` / `0.00 %`** | **`+1.60 FPS` · 0 tirones** |
| **VRAM en uso** | `4,760–4,852 MiB` | `4,755–5,219 MiB` | **`4,863–5,155 MiB`** (`5,033` avg) | **`−64 MiB` pico** |

---

### Integración opcional en 1 clic de `HelixSR 3.4.1 (HLX FSR 4.1.2 Full y Lite)` (incluida desde `v1.2.0`)

[HelixSR](https://github.com/lonewolf0622/HelixSR) ejecuta el modelo de reescalado IA **FSR 4.1.2** mediante cómputo **FP16 nativo** en tarjetas gráficas sin soporte oficial de FSR 4 ni instrucciones DP4a/XMX (**AMD RDNA 1 / `RX 5500–5700 XT`, RDNA 2 / `RX 6000` y NVIDIA GTX 10/16**). Los archivos de `HelixSR` **NO** se empaquetan dentro de este ZIP GPLv3: el launcher los descarga en 1 clic directamente desde [lonewolf0622/HelixSR (`v3.4.1`)](https://github.com/lonewolf0622/HelixSR/releases/tag/v3.4.1) con verificación **SHA-256 completa y por archivo**.

1. En **`Jugar`** o **`Ajustes → Reescalado y generación de fotogramas`**, elige **Reescalado: `FSR`** (modo **`Calidad`**, nitidez `0.5`) y en **`Variante FSR`** elige **`HLX FSR 4 Full (4.1.2 · Mejor calidad)`** *(Recomendada)* o **`HLX FSR 4 Lite (Más FPS)`**.
2. Pulsa **`Instalar HelixSR`** (o desde **`Componentes`**). El launcher verifica el SHA-256 y asegura automáticamente `AMD FidelityFX 2.4.0`.
3. Pulsa **`Jugar`**. Puedes alternar entre **`HLX FSR 4 Full`**, **`HLX FSR 4 Lite`**, **`Estándar (FSR 3.1)`** o **`XeSS`** cuando quieras (fallback seguro a `FSR 3.1` si no está instalado).

> **Tip recomendado contra tirones al conducir por zonas nuevas:** cambia **`Ajustes → Avanzado → Preparación de shaders`** a **`Completo (Full)`** y ejecuta **`Preparar shaders`** una sola vez.

---

### Base incluida de `v1.0.0` / `v1.1.0` / `v1.1.1`
- **Gestión avanzada de VRAM para 4–8 GB**: bloques iniciales de 32 MiB, techo dinámico `tex_cap` (`2/3`), reciclaje de fragmentos en `ownedslab`, recarga segura del terreno cercano, `AliasPool` en mosaicos, y recomendación VRAM precisa en `Configuración del PC` (`−1 nivel` en 6 GB, `−2 niveles` en 4 GB).
- **Estabilidad, CPU/Streaming y Audio SIMD**: elisión de ~28,930 root bindings/cuadro en `mesh_emu`, deduplicación de barreras UAV (`−84.6 %`), elisión de pases RT muertos en GPUs sin DXR, caché persistente ZLIB en `dstorage` (8 GiB), audio SIMD (AVX2+FMA DSP reverb, Opus IMDCT RTCD, XMA AVX2/SSE2 `#1020`), arreglo arena/terreno negro en RDNA1 (`PlainConditions`), y diario anti-crash PSO en AMD (`#3182`).
- **Modo Foto PNG (`#1756`), controles y Launcher en 12 idiomas**: exportación SDR PNG en `data\screenshots\photo-*.png`, sensibilidad y curvas por stick (`#2812`), ratón zurdo (`#1994`), detección en vivo de **HAGS** (WDDM) y driver por GPU, **4 perfiles LowSpec en 1 clic**, **`Restablecer recomendados`** total y detector **Resizable BAR / SAM**.

---

### Cómo actualizar desde `v1.0.0`, `v1.1.x` o `v1.2.0` sin perder partidas ni caché

> **Importante:** el ZIP de `v1.3.0` **NUNCA** incluye ni sobrescribe tus carpetas **`data/`** (partidas guardadas, fotos del Modo Foto y `settings.ini`), **`cache/`** (shaders y pipelines compilados), **`mods/`**, ni tus archivos **`launcher-config.json`**, **`bindings.ini`** o runtimes ya descargados (`D3D12/`, `xess/`, `fsr/`, `fsr-hlx/`, `dittosr/`, `SDL3.dll`).
> **0 % de invalidación de caché `VSH2`**: **NO necesitas volver a ejecutar `Preparar shaders`**.

#### Paso previo recomendado (respaldo rápido)
1. Cierra por completo GTA 6 y `vodka-launcher.exe`.
2. Por seguridad, haz una copia rápida de tu carpeta **`data\`** (contiene `data\7952987A\saves\`, `data\screenshots\` y `data\7952987A\settings.ini`).

#### Opción A — Actualizar encima de tu carpeta actual *(Recomendada)*
1. Abre tu carpeta existente de `Vodka-NoMesh-LowSpec`.
2. **Borra únicamente la carpeta `shader-replace\`** antigua (para instalar limpios los `292` archivos de `v1.3.0`). **No borres `data\`, `cache\`, `mods\`, `launcher-config.json`, `bindings.ini` ni los runtimes.**
3. Extrae el contenido completo de `vodka-nomesh-lowspec-v1.3.0-win64.zip` dentro de esa misma carpeta y acepta **Reemplazar archivos**.
4. Abre `vodka-launcher.exe` y pulsa **`Jugar`** directamente.

#### Opción B — Instalar en una carpeta nueva conservando tus datos
1. Extrae `vodka-nomesh-lowspec-v1.3.0-win64.zip` en una carpeta nueva (ej. `C:\VodkaLowSpec-1.3\`).
2. Copia desde tu carpeta anterior **`data\`**, **`cache\`**, **`mods\`**, **`launcher-config.json`** y **`bindings.ini`** (y tus runtimes `D3D12\`, `xess\`, `fsr\`, `fsr-hlx\`, `SDL3.dll` si no deseas descargarlos de nuevo).

---

### Instalación nueva (primera vez)

1. **Descarga** `vodka-nomesh-lowspec-v1.3.0-win64.zip` desde [Releases](https://github.com/sazory28/vodka-nomesh-lowspec/releases) y extráelo **completo** (incluyendo `shader-replace/`) en una carpeta limpia (ej. `C:\VodkaLowSpec\`).
2. **Verifica el `SHA-256`** (ver tabla abajo). Si aparece el aviso azul de **Windows Defender SmartScreen** (*«Windows protegió su PC»*), es normal en ejecutables open-source sin firma comercial de pago: pulsa **Más información → Ejecutar de todas formas** solo tras comprobar que el hash coincide con `SHA256SUMS.txt`.
3. **Abre `vodka-launcher.exe`** y selecciona la carpeta del juego (`game_scarlett_master.exe`). `vodka.exe` se detecta automáticamente.
4. **Revisa `Configuración del PC`:** Archivo de paginación administrado por el sistema (20+ GB libres), **Resizable BAR / SAM** activado en BIOS (`Above 4G Decoding` + `Re-Size BAR`), estado en vivo de **HAGS** y versión de driver.
5. **Ve a `Componentes`** y pulsa **`Instalar recomendados`** (`Agility SDK`, `SDL3`, `Intel XeSS`). Si quieres usar **`HLX FSR 4 Full/Lite`**, selecciona `FSR` + tu variante en `Jugar` o `Ajustes → Reescalado` y pulsa **`Instalar HelixSR`**.
6. **Pulsa `Preparar shaders`** (solo la primera vez; usa modo **`Completo (Full)`** en `Ajustes → Avanzado` si deseas minimizar los tirones en mapa abierto).
7. **Elige tu perfil LowSpec** (por defecto **`Equilibrado · 6 GB`**) y pulsa **`Jugar`**. Puedes experimentar libremente y volver a la base recomendada en 1 clic con **`Restablecer recomendados`**.

*(Consulta también [LEEME-INSTRUCCIONES.txt](LEEME-INSTRUCCIONES.txt) incluido dentro del ZIP.)*

---

### Verificación de integridad (`SHA-256`)

Ejecuta en PowerShell dentro de la carpeta donde extrajiste los archivos:

```powershell
Get-FileHash vodka-nomesh-lowspec-v1.3.0-win64.zip, vodka-launcher.exe, vodka.exe -Algorithm SHA256
```

| Archivo | SHA-256 |
| :--- | :--- |
| `vodka-nomesh-lowspec-v1.3.0-win64.zip` (`23.52 MB`) | `1904711D359F583380E30D146F25B921E528C4501D03A5FA9A0728421E4D5D77` |
| `vodka-launcher.exe` (`v1.3.0`) | `B523B043B083B79F82DCCA2678B5B0A4B61C51FC4479C1846403CF286A9DD42A` |
| `vodka.exe` (`LowSpec v1.3.0`, Fat LTO) | `8FBD46423152267A525E4FB6F9F0BE430D1A78C4DF2ADB84F314A53232D933BB` |

Los mismos hashes se publican en [SHA256SUMS.txt](SHA256SUMS.txt).

---

## English — `v1.3.0` Overview & Safe Upgrade Guide

**VODKA NoMesh LowSpec `v1.3.0`** fixes the white/cold overexposed character bug near windows on non-RT GPUs, adds **7 new optimized GPU shaders (14 `.hlsl`/`.dxil` variants)** plus **Fat LTO** for **`+2.3 to +3.1 FPS`** with zero visual loss and **0 % shader cache (`VSH2`) invalidation**.

### What's New in `v1.3.0`
- **White/cold character near windows fixed (`ambient.rs` / `draw.rs`)**: clamps the three ScreenProbes Specular GI UAVs (`outSpec2P`, `outSpecP`, `outSpecAlways`) against the diffuse ambient cap automatically on non-RT GPUs (`LARP_AMBIENT_SPEC_PROBE_CAP=1.0`, `0` to disable), without affecting SSR, water reflections, or RT GPUs. Also fixes `LARP_AMBIENT_AO_TAPS=4` for the `Max Performance` preset.
- **7 optimized GPU shaders + Fat LTO (`+2.3 to +3.1 FPS` on RX 5600 XT 6 GB, same settings + `HLX FSR 4 Full`)**:
  - `PS_CompositeNMB` (`6318f669e4f17d65`) & `CS_ComputeLuminanceBilateralGrid` (`fd46520032208bed`).
  - `CS_Gather_Classified_2 / _18 / _3 / _19` (`8bbcbda6008eaa37`, `776d835da5ffa646`, `915ed81ea580a276`, `87df99711607dd60`) with `groupshared march_k[]` invariant hoisting (`141 → 0` and `173 → 30` in-march raw loads).
  - `CS_ScreenProbes_ActivateRays` (`39f0e9aeb156a61c`, standalone `no-ray` path active automatically only on non-RT GPUs, `−88 %` instructions; `VODKA_RX_NO_RAY_EXTRA=0` to disable; RT GPUs untouched).
  - Real RX 5600 XT 6 GB gains vs `v1.2.0` (`1104×624 → 1664×936`, `HLX FSR 4 Full`, FG OFF): **Open areas `26.84 → 29.13 FPS` (`+2.29`)**, **Medium open world `23.88 → 27.03 FPS` (`+3.15`)**, **Dense city `22.78 → 25.17 FPS` (`+2.39`)**, **Very dense city `21.29 → 22.16 FPS`**, **`p95 47.68 ms`**, **`p99 53.65 ms`**, **`1 % Low 17.02 FPS`**, **`0.00 %` stutters `>100 ms` / `>200 ms`**.
- **Launcher `v1.3.0`**: updated bundled shader manifest (`292` files / `222` DXIL containers) and retains 1-click verified `HelixSR 3.4.1 (HLX FSR 4.1.2 Full & Lite)` integration.

### Safe Upgrade from `v1.0.0` / `v1.1.x` / `v1.2.0` (Keep Saves & Shader Cache)
> The `v1.3.0` ZIP **never** contains or overwrites `data/`, `cache/`, `mods/`, `launcher-config.json`, `bindings.ini`, or downloaded runtimes (`D3D12/`, `xess/`, `fsr/`, `fsr-hlx/`, `SDL3.dll`). **No `Prepare Shaders` rebuild is required (0 % `VSH2` cache invalidation).**

1. Close GTA 6 and `vodka-launcher.exe`, and optionally back up `data/` (`data\7952987A\saves\`).
2. **In-place upgrade (Recommended)**: delete only the old `shader-replace/` folder, extract `vodka-nomesh-lowspec-v1.3.0-win64.zip` over your existing folder, accept replacing files, and launch `vodka-launcher.exe`.
3. **Fresh-folder upgrade**: extract into a new folder and copy `data/`, `cache/`, `mods/`, `launcher-config.json`, `bindings.ini` (and your runtime folders) from your previous install.

---

## Compilar desde el código fuente / Build from Source

Requisitos: Rust (`cargo`), MSVC Build Tools + Windows 10/11 SDK (`dxc.exe`), Node.js (`npm`).

```powershell
# 1. Compilar el motor vodka.exe (Fat LTO)
$env:VODKA_BUILD_ID = "lowspec-1.3.0"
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
