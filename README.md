# VODKA NoMesh LowSpec `v1.2.0`

**Edición optimizada de VODKA NoMesh para GPUs de 4–8 GB VRAM y tarjetas sin Mesh Shaders (AMD Radeon RX y NVIDIA GeForce GTX/RTX)**
*Optimized VODKA NoMesh edition for 4–8 GB VRAM GPUs and GPUs without hardware Mesh Shaders (AMD Radeon RX & NVIDIA GeForce GTX/RTX)*

> Basado en **VODKA NoMesh `v0.8.6`** ([cgz12345/larp-nomesh-patch](https://github.com/cgz12345/larp-nomesh-patch)) con backports selectivos de **VODKA `v0.7.2–v0.7.7`** ([skuza-oss/vodka](https://github.com/skuza-oss/vodka)) y **VODKA Legacy `v0.8.7–v0.8.8`** ([cgz12345/vodka-legacy](https://github.com/cgz12345/vodka-legacy)) bajo licencia **GNU GPLv3**.
> **Este repositorio y sus lanzamientos NO contienen archivos del juego, ejecutables del título (`game_scarlett_master.exe`), partidas guardadas, cachés de shaders ni DLLs propietarias de terceros.**

---

## Español — Novedades `v1.2.0`, HelixSR (FSR 4.1.2) y guía rápida

### Novedad principal `v1.2.0`: Integración opcional en 1 clic de `HelixSR 3.4.1 (HLX FSR 4.1.2 Full y Lite)`

**¿Qué es y para qué sirve?**
[HelixSR](https://github.com/lonewolf0622/HelixSR) ejecuta el modelo de reescalado IA **FSR 4.1.2** mediante cómputo **FP16 nativo** en tarjetas gráficas que **no** tienen soporte oficial de FSR 4 ni instrucciones DP4a/XMX — ideal para **AMD Radeon RDNA 1 (`RX 5500 / 5600 / 5700 XT`), RDNA 2 (`RX 6000`) y NVIDIA GTX 10/16**. En la RX 5600 XT 6 GB sustituye el coste elevado del fallback de Intel XeSS, logrando **más FPS en ciudad densa, menor latencia `p95`/`p99` y excelente nitidez visual**.

> **Licencia y seguridad:** los archivos de `HelixSR` **NO** se empaquetan dentro del ZIP de VODKA NoMesh LowSpec. El launcher los descarga bajo demanda en 1 clic directamente desde el lanzamiento oficial de [lonewolf0622/HelixSR (`v3.4.1`)](https://github.com/lonewolf0622/HelixSR/releases/tag/v3.4.1), verifica tanto el **SHA-256 del ZIP completo** como el de **cada archivo extraído** (`fsr-hlx\full\` y `fsr-hlx\lite\`), y enlaza automáticamente las DLL oficiales de `AMD FidelityFX 2.4.0`.

#### Comparativa real medida en hardware (`RX 5600 XT 6 GB`, mismos ajustes)
Probado en **AMD Radeon RX 5600 XT 6 GB + Intel i5-10400F + 16 GB RAM + ReBAR** (`1664×936`, reescalado **Calidad `1104×624`**, nitidez `0.5`, **FG OFF**, texturas `−1`, distancia `75 %`, multitud/tráfico `65 %`, sombras `far`):

| Métrica (RX 5600 XT 6 GB, mismos ajustes) | Intel XeSS Calidad (`v1.1.0`) | `HLX FSR 4 Lite` | **`HLX FSR 4 Full (4.1.2)`** *(Recomendada)* |
| :--- | :---: | :---: | :---: |
| **FPS promedio global** | 23.24 FPS (`43.03 ms`) | 24.30 FPS (`41.15 ms`) | **24.75 FPS (`40.41 ms`)** (`+1.51 FPS`) |
| **Mediana FPS** | — | **25.06 FPS** | **24.87 FPS** |
| **Ciudad densa (`6000–7499 draws`)** | 21.20 FPS (`47.17 ms`) | **23.81 FPS (`+2.61 FPS`)** | **22.78 FPS (`+1.58 FPS`)** |
| **Mundo abierto medio (`4500–5999 draws`)** | 23.10 FPS (`43.29 ms`) | **24.57 FPS (`+1.47 FPS`)** | 23.88 FPS (picos `27.5`) |
| **Zonas abiertas (`3000–4499 draws`)** | — | 26.60 FPS | **26.84 FPS** (picos `29.2`) |
| **Frametime `p95` / `p99`** | — / `58.94 ms` | `51.80 ms` / `61.18 ms` | **`49.99 ms` / `56.11 ms`** *(récord)* |
| **Tirones `>100 ms` / `>200 ms`** | `0.07 %` / `0.00 %` | `0.15 %` / `0.05 %` | **`0.03 %` / `0.01 %`** *(récord)* |
| **VRAM en uso** | `4,760–4,852 MB` | `5,035–5,125 MB` | **`4,680–5,172 MB`** |

#### ¿Qué variante elegir y cómo activarla en 1 clic?
- **`HLX FSR 4 Full (4.1.2 · Mejor calidad)`** *(Recomendada)*: la mejor nitidez en bordes, follaje y detalle fino junto con los mejores `p95`/`p99` y la menor tasa de tirones (`0.03 % >100 ms`).
- **`HLX FSR 4 Lite (Más FPS)`**: máxima ganancia en ciudad muy congestionada (`+2.61 FPS` / `−5.16 ms` frente a XeSS) con calidad visual muy similar.
- **`Estándar (AMD FSR 3.1)`**: mantiene el reescalador oficial de AMD FidelityFX 2.4.0 por defecto.

**Pasos (sin copiar DLLs a mano):**
1. En **`Jugar`** o en **`Ajustes → Reescalado y generación de fotogramas`**, elige **Reescalado: `FSR`** (modo **`Calidad`**, nitidez `0.5`) y selecciona en **`Variante FSR`** la opción **`HLX FSR 4 Full`** o **`HLX FSR 4 Lite`**.
2. Pulsa el botón **`Instalar HelixSR`** que aparece en pantalla (o ve a **`Componentes`** y pulsa **`Instalar`** en **`HelixSR 3.4.1 (HLX FSR 4.1.2)`**). El launcher descarga, verifica por SHA-256 y asegura automáticamente `AMD FidelityFX 2.4.0` + `HelixSR`.
3. Pulsa **`Jugar`**. Puedes alternar libremente entre **`HLX FSR 4 Full`**, **`HLX FSR 4 Lite`**, **`Estándar (FSR 3.1)`** o **`XeSS`** cuando quieras (si `HelixSR` no está instalado aún, el launcher hace fallback seguro a `FSR 3.1` estándar sin crashear).

> **Tip recomendado contra tirones al conducir por zonas nuevas:** si notas micro-pausas al recorrer el mapa por compilación de pipelines en vivo, cambia **`Ajustes → Avanzado → Preparación de shaders`** a **`Completo (Full)`** y ejecuta **`Preparar shaders`** una sola vez.

---

### Base incluida de `v1.1.0` / `v1.1.1` (motor `vodka.exe` sin cambios, 0 % invalidación de caché)
- **Gestión avanzada de VRAM para 4–8 GB** (`−376 a −468 MB VRAM` y `−877 a −1,241 MB RAM` frente a `v1.0.0`): bloques iniciales de texturas de 32 MiB, techo dinámico `tex_cap` (`2/3`), reciclaje de fragmentos en `ownedslab`, recarga segura del terreno cercano y corrección de recomendación VRAM en `Configuración del PC` (**`−1 nivel`** en 6 GB, `−2 niveles` solo en 4 GB).
- **Estabilidad y CPU/Streaming/Audio SIMD**: elisión de ~28,930 root bindings/frame en `mesh_emu`, caché persistente ZLIB en `dstorage` (8 GiB), audio SIMD (AVX2+FMA DSP reverb, Opus IMDCT RTCD, XMA AVX2/SSE2 `#1020`), guardas de barreras/copias Legacy y **diario de recuperación de PSO en AMD (`#3182`)**.
- **Modo Foto PNG (`#1756`), controles y Launcher en 12 idiomas**: exportación automática SDR PNG en `data\screenshots\photo-*.png`, corrección no-16:9 (`RDNA #118`), sensibilidad y curvas independientes por stick (`#2812`), ratón zurdo (`#1994`), detección en vivo de **HAGS** (WDDM), versión de controlador por GPU, **4 perfiles LowSpec en 1 clic**, **`Restablecer recomendados`** total y detector **Resizable BAR / SAM**.

---

### Cómo actualizar desde `v1.0.0`, `v1.1.0` o `v1.1.1` sin perder partidas ni caché

> **Importante:** el ZIP de `v1.2.0` **NUNCA** incluye ni sobrescribe tus carpetas **`data/`** (partidas guardadas, fotos del Modo Foto y `settings.ini`), **`cache/`** (shaders y pipelines compilados), **`mods/`**, ni tus archivos **`launcher-config.json`**, **`bindings.ini`** o runtimes ya descargados (`D3D12/`, `xess/`, `fsr/`, `fsr-hlx/`, `dittosr/`, `SDL3.dll`).
> Además, `vodka.exe` es 100 % idéntico al de `v1.1.0`/`v1.1.1` (**0 % de invalidación de caché `VSH2`**): **NO necesitas volver a ejecutar `Preparar shaders`**.

#### Paso previo recomendado (respaldo en 5 segundos)
1. Cierra por completo GTA 6 y `vodka-launcher.exe`.
2. Por seguridad, haz una copia rápida de tu carpeta **`data\`** (contiene `data\7952987A\saves\`, `data\screenshots\` y `data\7952987A\settings.ini`).

#### Opción A — Actualizar encima de tu carpeta actual *(Recomendada)*
1. Abre tu carpeta existente de `Vodka-NoMesh-LowSpec`.
2. **Borra únicamente la carpeta `shader-replace\`** antigua (si vienes de `v1.0.0`). **No borres `data\`, `cache\`, `mods\`, `launcher-config.json`, `bindings.ini` ni los runtimes.**
3. Extrae el contenido completo de `vodka-nomesh-lowspec-v1.2.0-win64.zip` dentro de esa misma carpeta y acepta **Reemplazar archivos**.
4. Abre `vodka-launcher.exe` y pulsa **`Jugar`** directamente (o prueba `HLX FSR 4 Full/Lite` en 1 clic).

#### Opción B — Instalar en una carpeta nueva conservando tus datos
1. Extrae `vodka-nomesh-lowspec-v1.2.0-win64.zip` en una carpeta nueva (ej. `C:\VodkaLowSpec-1.2\`).
2. Copia desde tu carpeta anterior **`data\`**, **`cache\`**, **`mods\`**, **`launcher-config.json`** y **`bindings.ini`** (y tus runtimes `D3D12\`, `xess\`, `fsr\`, `SDL3.dll` si no deseas descargarlos de nuevo).

---

### Instalación nueva (primera vez)

1. **Descarga** `vodka-nomesh-lowspec-v1.2.0-win64.zip` desde [Releases](https://github.com/sazory28/vodka-nomesh-lowspec/releases) y extráelo **completo** (incluyendo `shader-replace/`) en una carpeta limpia (ej. `C:\VodkaLowSpec\`).
2. **Verifica el `SHA-256`** (ver tabla abajo). Si aparece el aviso azul de **Windows Defender SmartScreen** (*«Windows protegió su PC»*), es normal en ejecutables open-source sin firma comercial de pago: pulsa **Más información → Ejecutar de todas formas** solo tras comprobar que el hash coincide con `SHA256SUMS.txt`.
3. **Abre `vodka-launcher.exe`** y selecciona la carpeta del juego (`game_scarlett_master.exe`). `vodka.exe` se detecta automáticamente.
4. **Revisa `Configuración del PC`:** Archivo de paginación administrado por el sistema (20+ GB libres), **Resizable BAR / SAM** activado en BIOS (`Above 4G Decoding` + `Re-Size BAR`), estado en vivo de **HAGS** y versión de driver.
5. **Ve a `Componentes`** y pulsa **`Instalar recomendados`** (`Agility SDK`, `SDL3`, `Intel XeSS`). Si quieres usar **`HLX FSR 4 Full/Lite`**, selecciona `FSR` + tu variante en `Jugar` o `Ajustes → Reescalado` y pulsa **`Instalar HelixSR`**.
6. **Pulsa `Preparar shaders`** (solo la primera vez; usa modo **`Completo (Full)`** en `Ajustes → Avanzado` si deseas minimizar al máximo los tirones en mapa abierto).
7. **Elige tu perfil LowSpec** (por defecto **`Equilibrado · 6 GB`**) y pulsa **`Jugar`**. Puedes experimentar libremente y volver a la base recomendada en 1 clic con **`Restablecer recomendados`**.

*(Consulta también [LEEME-INSTRUCCIONES.txt](LEEME-INSTRUCCIONES.txt) incluido dentro del ZIP.)*

---

### Verificación de integridad (`SHA-256`)

Ejecuta en PowerShell dentro de la carpeta donde descargaste o extrajiste los archivos:

```powershell
Get-FileHash vodka-nomesh-lowspec-v1.2.0-win64.zip, vodka-launcher.exe, vodka.exe -Algorithm SHA256
```

| Archivo | SHA-256 |
| :--- | :--- |
| `vodka-nomesh-lowspec-v1.2.0-win64.zip` | `E51DDF4C034164FBB13460E23EFA360F49A2006CC6334FFCD1DF1724893068DD` |
| `vodka-launcher.exe` (`v1.2.0`) | `2AB7BC7045A6CA3F04C809757DF20B5E6B1CE9C69A6362038B1169E5ADF50FC7` |
| `vodka.exe` (`LowSpec v1.1.0`) | `88D04D07318B5B7CC45FCF035DB9BF4DCF9E902E4AEEEA7252B064EB46C50384` |

Los mismos hashes se publican en [SHA256SUMS.txt](SHA256SUMS.txt).

---

## English — `v1.2.0` Overview, HelixSR (HLX FSR 4.1.2) & Safe Upgrade Guide

**VODKA NoMesh LowSpec `v1.2.0`** adds **1-click verified integration of `HelixSR 3.4.1 (HLX FSR 4.1.2 Full & Lite)`** directly inside `vodka-launcher.exe`, on top of the `v1.1.0`/`v1.1.1` engine (`vodka.exe` is bit-identical with **0 % shader cache invalidation**).

### What's New in `v1.2.0`
- **1-click verified `HelixSR 3.4.1` runtime (`Runtimes` / `Componentes`)**: downloads `HelixSR-3.4.1.zip` directly from official upstream ([lonewolf0622/HelixSR](https://github.com/lonewolf0622/HelixSR/releases/tag/v3.4.1)), verifies both the full archive SHA-256 and each extracted file (`fsr-hlx/full/` & `fsr-hlx/lite/`), and keeps our GPLv3 ZIP free of third-party binaries.
- **`FSR Variant` selector** in **Play → Quick settings** and **Settings → Upscaling & Frame Gen** (localized in all 12 languages):
  - **`HLX FSR 4 Full (4.1.2 · Best quality)`** *(Recommended)*: best visual sharpness & stability on RDNA 1/2 and non-FSR-4 GPUs — measured **`24.75 FPS`** avg (`+1.51 FPS` vs XeSS), **`+1.58 FPS`** in dense city (`22.78` vs `21.20 FPS`), **`p95 49.99 ms`**, **`p99 56.11 ms`**, and **`0.03 %` stutters `>100 ms`** on RX 5600 XT 6 GB (`1104×624 → 1664×936`, FG OFF).
  - **`HLX FSR 4 Lite (Max FPS)`**: highest dense-city FPS (**`23.81 FPS`**, **`+2.61 FPS` / `−5.16 ms`** vs XeSS, **`25.06 FPS`** median).
  - **`Standard (AMD FSR 3.1)`**: default AMD FidelityFX 2.4.0 upscaler.
- **Zero manual DLL copying**: clicking **Install HelixSR** automatically ensures `AMD FidelityFX 2.4.0` is verified too, syncs the official AMD loader/FG DLLs beside the chosen variant on launch, and safely falls back to stock `fsr/` if HelixSR isn't installed yet.
- **Traversal stutter tip**: setting **Settings → Advanced → Shader preparation → `Full`** and running **Prepare Shaders** once removes most live-pipeline hitches when exploring new areas.

### Safe Upgrade from `v1.0.0` / `v1.1.0` / `v1.1.1` (Keep Saves & Shader Cache)
> The `v1.2.0` ZIP **never** contains or overwrites `data/`, `cache/`, `mods/`, `launcher-config.json`, `bindings.ini`, or downloaded runtimes (`D3D12/`, `xess/`, `fsr/`, `fsr-hlx/`, `SDL3.dll`). **No `Prepare Shaders` rebuild is required.**

1. Close GTA 6 and `vodka-launcher.exe`, and optionally back up `data/` (`data\7952987A\saves\`).
2. **In-place upgrade (Recommended)**: delete only the old `shader-replace/` folder (if upgrading from `v1.0.0`), extract `vodka-nomesh-lowspec-v1.2.0-win64.zip` over your existing folder, accept replacing files, and launch `vodka-launcher.exe`.
3. **Fresh-folder upgrade**: extract into a new folder and copy `data/`, `cache/`, `mods/`, `launcher-config.json`, `bindings.ini` (and your runtime folders) from your previous install.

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

Distribuido bajo **GNU General Public License v3.0** ([LICENSE](LICENSE)). Consulta [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) para los créditos completos a **VODKA (`skuza`)**, **VODKA NoMesh / Legacy (`cgz12345`)**, **LARP**, **HelixSR (`lonewolf0622`)** y componentes de terceros.
