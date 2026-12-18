# VODKA NoMesh LowSpec `v1.1.1`

**Edición optimizada de VODKA NoMesh para GPUs de 4–8 GB VRAM y tarjetas sin Mesh Shaders (AMD Radeon RX y NVIDIA GeForce GTX/RTX)**
*Optimized VODKA NoMesh edition for 4–8 GB VRAM GPUs and GPUs without hardware Mesh Shaders (AMD Radeon RX & NVIDIA GeForce GTX/RTX)*

> Basado en **VODKA NoMesh `v0.8.6`** ([cgz12345/larp-nomesh-patch](https://github.com/cgz12345/larp-nomesh-patch)) con backports selectivos de **VODKA `v0.7.2–v0.7.7`** ([skuza-oss/vodka](https://github.com/skuza-oss/vodka)) y **VODKA Legacy `v0.8.7–v0.8.8`** ([cgz12345/vodka-legacy](https://github.com/cgz12345/vodka-legacy)) bajo licencia **GNU GPLv3**.
> **Este repositorio y sus lanzamientos NO contienen archivos del juego, ejecutables del título (`game_scarlett_master.exe`), partidas guardadas ni cachés de shaders.**

---

## Español — Novedades `v1.1.1`, actualización segura y guía rápida

> **Parche `v1.1.1`:** corrige el aviso de **`Configuración del PC → Ajustes para tu VRAM`** en tarjetas de **6 GB VRAM** para que recomiende y aplique **texturas `−1 nivel`** (perfil LowSpec de 6 GB) en lugar de pedir `−2 niveles`, conservando la nitidez del personaje y del mundo (`−2 niveles` se mantiene solo para tarjetas de **4 GB VRAM**). El motor `vodka.exe` y el caché de shaders permanecen 100 % idénticos a `v1.1.0`.

### Resultados reales medidos en hardware (`v1.0.0` vs `v1.1.0`)
Probado en **AMD Radeon RX 5600 XT 6 GB + Intel i5-10400F + 16 GB RAM + ReBAR** con exactamente la misma configuración (`1664×936`, XeSS Calidad, FG OFF, texturas −1, distancia 75 %, multitud/tráfico 65 %, sombras `far`):

| Métrica (RX 5600 XT 6 GB, mismos ajustes) | LowSpec `v1.0.0` | **LowSpec `v1.1.0`** | Diferencia |
| :--- | :---: | :---: | :---: |
| FPS promedio global | 22.40 FPS (`44.65 ms`) | **23.24 FPS (`43.03 ms`)** | **+0.84 FPS (`−1.62 ms`)** |
| **1 % Low global (fluidez real)** | 8.18 FPS | **11.01 FPS** | **+34.6 % (+2.83 FPS)** |
| Frametime p99 | 64.29 ms | **58.94 ms** | **−5.35 ms** |
| Tirones `>100 ms` | 0.16 % | **0.07 %** | **−56 % menos tirones** |
| Tirones `>200 ms` en mundo abierto | — | **0.00 %** | Sin congelamientos |
| Mundo abierto (ciudad y recorrido) | 20.98–21.08 FPS | **24.35–25.17 FPS** | **1 % low `14.20 → 18.52 FPS`** |
| **VRAM en uso** | 5,228 MB | **4,760–4,852 MB** | **−376 a −468 MB VRAM** |
| **RAM del proceso (commit)** | 15,592 MB | **14,351–14,715 MB** | **−877 a −1,241 MB RAM** |
| Invalidación de caché de shaders (`VSH2`) | — | **0 %** (`19,109` reutilizados) | **Sin re-preparar shaders** |

*(Frente a VODKA NoMesh `0.8.6` base en la misma RX 5600 XT, LowSpec ya sumaba +3 FPS en ciudad densa, −84.6 % barreras `scoped_barriers` en `mesh_emu` y la corrección del terreno/arena negra en AMD RDNA1.)*

### Qué trae `v1.1.0`
- **Gestión avanzada de VRAM para 4–8 GB** *(backport `VODKA 0.7.2–0.7.7` + `Legacy 0.8.7–0.8.8`)*: bloques iniciales de texturas de 32 MiB en budgets ajustados, techo dinámico `tex_cap` (`2/3` del presupuesto), reciclaje automático de fragmentos en `ownedslab`, mejoras en `sparse`/`pager`/`shadow` y recarga segura del terreno cercano.
- **Estabilidad y protección anti-crash**: endurecimiento de transiciones de copia/barreras en GPUs Legacy, omisión de preparaciones anidadas (`#3028`) y **diario de recuperación de PSO en AMD** (`#3182`) para evitar bloqueos de arranque en drivers Radeon.
- **CPU, streaming y audio SIMD**:
  - **Elisión de root bindings en `mesh_emu`** (~28,930 bindings redundantes ahorrados por frame en RX 5600 XT).
  - **Caché persistente ZLIB en `dstorage`** (hasta 8 GiB, escritura agrupada de 256 KiB y desalojo fuera del lock) para reducir tirones de carga al conducir rápido.
  - **Audio acelerado por SIMD**: reverb DSP en AVX2+FMA, IMDCT RTCD en `larp-opus` y decodificador XMA en AVX2/SSE2 (con corrección `#1020`).
- **Modo Foto en PNG a resolución completa (`#1756`) y corrección no-16:9 (`RDNA #118`)**: al sacar fotos dentro del juego se exportan automáticamente como PNG SDR limpios en `data\screenshots\photo-*.png`.
- **Controles y Launcher `v1.1.0`**:
  - Sensibilidad y curvas cuadráticas independientes para **stick izquierdo y stick derecho** (`#2812`, en `Ajustes → Controles` y menú `F10`) + soporte para **botones del ratón intercambiados (zurdos)** (`#1994`).
  - Detección en vivo de **HAGS** vía WDDM y **versión exacta del controlador por GPU** en `Configuración del PC`.
  - Mantiene el **100 % de LowSpec `v1.0.0`** (4 perfiles en 1 clic, `Restablecer recomendados` total, detector `Resizable BAR / SAM`, `Preparar shaders` sincronizado con `LARP_AMD_FAST_FP` y todas las pestañas oficiales de VODKA en 12 idiomas).

---

### Cómo actualizar desde `v1.0.0` o `v1.1.0` sin perder tus partidas ni tu caché

> **Importante:** el ZIP de `v1.1.1` **NUNCA** incluye ni sobrescribe tus carpetas **`data/`** (partidas guardadas, fotos del Modo Foto y `settings.ini`), **`cache/`** (shaders y pipelines compilados), **`mods/`**, ni tus archivos **`launcher-config.json`**, **`bindings.ini`** o los runtimes ya descargados (`D3D12/`, `xess/`, `fsr/`, `dittosr/`, `SDL3.dll`).
> Además, `v1.1.1` mantiene **0 % de invalidación de caché `VSH2`**: **NO necesitas volver a ejecutar `Preparar shaders`**.

#### Paso previo recomendado (respaldo en 5 segundos)
1. Cierra por completo GTA 6 y `vodka-launcher.exe`.
2. Por seguridad, haz una copia rápida de tu carpeta **`data\`** (contiene tus partidas en `data\7952987A\saves\`, tus fotos en `data\screenshots\` y `data\settings.ini`).

#### Opción A — Actualizar encima de tu carpeta actual *(Recomendada)*
1. Abre tu carpeta existente de `Vodka-NoMesh-LowSpec`.
2. **Borra únicamente la carpeta `shader-replace\`** antigua (para evitar mezclar archivos de versiones anteriores). **No borres `data\`, `cache\`, `mods\`, `launcher-config.json`, `bindings.ini` ni los runtimes.**
3. Extrae el contenido completo de `vodka-nomesh-lowspec-v1.1.1-win64.zip` dentro de esa misma carpeta y acepta **Reemplazar archivos**.
4. Abre `vodka-launcher.exe` y pulsa **`Jugar`** directamente. Tu caché de shaders y tus partidas seguirán intactas.

#### Opción B — Instalar en una carpeta nueva conservando tus datos
1. Extrae `vodka-nomesh-lowspec-v1.1.1-win64.zip` en una carpeta nueva (ej. `C:\VodkaLowSpec-1.1\`).
2. Copia desde tu carpeta anterior las carpetas **`data\`**, **`cache\`** y **`mods\`**, más los archivos **`launcher-config.json`** y **`bindings.ini`** (también puedes importar partidas desde `Ajustes → Juego y rutas`).
3. Copia también tus carpetas de runtimes (`D3D12\`, `xess\`, `fsr\`, `SDL3.dll`) o vuelve a pulsar `Instalar recomendados` en la pestaña `Componentes`.

---

### Instalación nueva (primera vez)

1. **Descarga** `vodka-nomesh-lowspec-v1.1.1-win64.zip` desde [Releases](https://github.com/sazory28/vodka-nomesh-lowspec/releases) y extráelo **completo** (incluyendo `shader-replace/`) en una carpeta limpia (ej. `C:\VodkaLowSpec\`).
2. **Verifica el `SHA-256`** (ver tabla abajo). Si aparece el aviso azul de **Windows Defender SmartScreen** (*«Windows protegió su PC»*), es normal en ejecutables open-source sin firma comercial de pago: pulsa **Más información → Ejecutar de todas formas** solo tras comprobar que el hash coincide con `SHA256SUMS.txt`.
3. **Abre `vodka-launcher.exe`** y selecciona la carpeta de tu juego (donde está `game_scarlett_master.exe`). `vodka.exe` se detecta automáticamente.
4. **Revisa `Configuración del PC`:**
   - Deja el **Archivo de paginación de Windows** administrado por el sistema (mínimo 20 GB libres en disco).
   - Comprueba **Resizable BAR / SAM**: si aparece desactivado, entra a la BIOS y activa **`Above 4G Decoding`** + **`Resizable BAR Support`** (en modo UEFI).
   - Revisa el estado en vivo de **HAGS** y la **versión de controlador** detectada para tu GPU.
5. **Ve a `Componentes`** y pulsa **`Instalar recomendados`** (descarga y verifica por SHA-256 `D3D12 Agility SDK`, `SDL3` e `Intel XeSS`).
6. **Pulsa `Preparar shaders`** (solo la primera vez): escanea los contenedores (~1–2 min) y compila la caché local `VSH2` en `cache\`. **No cierres el launcher aunque tarde varios minutos.**
7. **Elige tu perfil LowSpec** (por defecto **`Equilibrado · 6 GB`**) y pulsa **`Jugar`**:
   - En la primera entrada al mundo compila pipelines D3D12 en segundo plano; desde la segunda sesión carga mucho más rápido y fluido.
   - **Nota sobre Frame Generation (`2× / 3× / 4×`):** viene desactivado por defecto en 6 GB porque el overhead de memoria suele reducir la fluidez nativa; puedes probarlo libremente y volver atrás en 1 clic con **`Restablecer recomendados`**.

*(Consulta también [LEEME-INSTRUCCIONES.txt](LEEME-INSTRUCCIONES.txt) incluido dentro del ZIP.)*

---

### Verificación de integridad (`SHA-256`)

Ejecuta en PowerShell dentro de la carpeta donde descargaste o extrajiste los archivos:

```powershell
Get-FileHash vodka-nomesh-lowspec-v1.1.1-win64.zip, vodka-launcher.exe, vodka.exe -Algorithm SHA256
```

| Archivo | SHA-256 |
| :--- | :--- |
| `vodka-nomesh-lowspec-v1.1.1-win64.zip` | `8779FE541C9DC77ED7C31C8BD694E42B8346E66F80FC88666D866E8AD2F6E812` |
| `vodka-launcher.exe` (`v1.1.1`) | `8A0575AF193D9594AF3A6638095BCBA7D8D01A8BDFCF57C461C6A90D261FDFEC` |
| `vodka.exe` (`LowSpec v1.1.0`) | `88D04D07318B5B7CC45FCF035DB9BF4DCF9E902E4AEEEA7252B064EB46C50384` |

Los mismos hashes (incluido el del archivo `.zip`) se publican en [SHA256SUMS.txt](SHA256SUMS.txt).

---

## English — `v1.1.1` Overview & Safe Upgrade Guide

**VODKA NoMesh LowSpec `v1.1.1`** is a community optimization fork of **VODKA NoMesh `v0.8.6`** with selective zero-shader-rebuild backports from **VODKA `v0.7.2–v0.7.7`** (`skuza-oss/vodka`) and **VODKA Legacy `v0.8.7–v0.8.8`** (`cgz12345/vodka-legacy`), tailored for **4–8 GB VRAM** and **non-Mesh-Shader / non-RT GPUs** (both **AMD Radeon RX** and **NVIDIA GeForce GTX/RTX**).

- **`v1.1.1` hotfix**: fixes **PC Setup → Settings for your VRAM** on 6 GB GPUs (`5–6.9 GB`) so it recommends and applies **Texture Detail `−1 level`** (`LowSpec 6 GB VRAM profile`) instead of prompting for `−2 levels` (4 GB GPUs `< 5 GB` still recommend `−2 levels`). `vodka.exe` is unchanged from `v1.1.0`.

### What's New in `v1.1.0` (Tested on RX 5600 XT 6 GB vs `v1.0.0`)
- **+34.6 % 1% Low FPS** (`8.18 → 11.01 FPS`), **−5.35 ms p99** (`64.29 → 58.94 ms`), **−56 % `>100 ms` stutters**, **0.00 % `>200 ms` hitches** in open world, **−376 to −468 MB VRAM**, and **−877 to −1,241 MB commit RAM**, with **0 % shader cache invalidation**.
- **VRAM 4–8 GB & stability**: 32 MiB initial texture blocks, dynamic `tex_cap` (`2/3` budget), `ownedslab` commit budgeting & fragment reclamation, hardened legacy copy/barrier transitions, nested shader-prep guard (`#3028`), and AMD startup PSO crash recovery journal (`#3182`).
- **CPU, streaming & audio SIMD**: `mesh_emu` root binding elision (~28,930 elided/frame), persistent 8 GiB plain-ZLIB `dstorage` store + 256 KiB batching + off-lock `inflate_cache` eviction, AVX2+FMA DSP reverb, `larp-opus` IMDCT RTCD, and AVX2/SSE2 SIMD XMA decoder (`#1020`).
- **Photo Mode PNG, controls & launcher**: full-resolution SDR PNG export (`#1756`, saved to `data/screenshots/photo-*.png`), non-16:9 phone photo pitch fix (`RDNA #118`), independent left/right stick sensitivity & quadratic curves (`#2812`), swapped left-handed mouse buttons (`#1994`), live WDDM HAGS check, and per-adapter GPU driver version reporting.

### How to Upgrade Safely from `v1.0.0` / `v1.1.0` (Without Losing Saves or Shader Cache)
> The `v1.1.1` ZIP **never** contains or overwrites `data/` (saves, `settings.ini`, screenshots), `cache/` (compiled shaders & pipelines), `mods/`, `launcher-config.json`, `bindings.ini`, or downloaded runtimes (`D3D12/`, `xess/`, `fsr/`, `SDL3.dll`). **You do NOT need to re-run `Prepare Shaders`.**

1. Close GTA 6 and `vodka-launcher.exe`, and optionally make a quick backup copy of your **`data/`** folder (`data\7952987A\saves\`).
2. **In-place upgrade (Recommended)**: delete **only** the old `shader-replace/` folder, extract `vodka-nomesh-lowspec-v1.1.1-win64.zip` over your existing folder, accept replacing files, and launch `vodka-launcher.exe` → **Play**.
3. **Fresh-folder upgrade**: extract into a new folder and copy `data/`, `cache/`, `mods/`, `launcher-config.json`, `bindings.ini` (and optionally your runtime folders) from your previous folder, or use the built-in Save Importer in **Settings → Game & Paths**.

### Quick Setup (First-Time Users)
1. Extract `vodka-nomesh-lowspec-v1.1.1-win64.zip` completely (including `shader-replace/`) into one clean folder and verify `SHA-256` against `SHA256SUMS.txt` (SmartScreen may warn on unsigned open-source `.exe` files).
2. Run `vodka-launcher.exe`, select your game folder (`game_scarlett_master.exe`), check **PC Setup** (pagefile, BIOS Resizable BAR, live HAGS & driver version), and install recommended **Runtimes** (`Agility SDK`, `SDL3`, `Intel XeSS`).
3. Run **Prepare Shaders** once, then click **Play**.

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

Distribuido bajo **GNU General Public License v3.0** ([LICENSE](LICENSE)). Consulta [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) para los créditos completos a **VODKA (`skuza`)**, **VODKA NoMesh / Legacy (`cgz12345`)**, **LARP** y componentes de terceros.
