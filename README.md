# VODKA NoMesh LowSpec `v1.5.0`

**Edición optimizada de VODKA NoMesh para tarjetas de 4–8 GB y tarjetas sin Mesh Shaders (AMD Radeon RX, NVIDIA GeForce GTX/RTX, Intel Arc y APUs)**
*Optimized VODKA NoMesh edition for 4–8 GB GPUs and GPUs without hardware Mesh Shaders. [English below](#english).*

> Basado en **VODKA NoMesh `v0.8.6`** ([cgz12345/larp-nomesh-patch](https://github.com/cgz12345/larp-nomesh-patch)) con backports selectivos de **VODKA** ([skuza-oss/vodka](https://github.com/skuza-oss/vodka)) y **VODKA Legacy** ([cgz12345/vodka-legacy](https://github.com/cgz12345/vodka-legacy)), bajo licencia **GNU GPLv3**.
> **Este repositorio y sus lanzamientos NO contienen archivos del juego, partidas guardadas, cachés de shaders ni DLLs propietarias de terceros.** Necesitas tu propia copia del juego.

### ¿Vienes de otra versión? Tus partidas no se borran

Están en la carpeta `data` de tu versión anterior. Abre el launcher nuevo y pulsa **`Traer mis partidas`**, o sigue la guía [COMO-CONSERVAR-TUS-PARTIDAS.txt](COMO-CONSERVAR-TUS-PARTIDAS.txt). **No borres la carpeta antigua hasta ver tus partidas en la nueva.**

---

## Empezar a jugar

1. **Descarga** `vodka-nomesh-lowspec-v1.5.0-win64.zip` desde [Releases](https://github.com/sazory28/vodka-nomesh-lowspec/releases) y extráelo **completo** en una carpeta, por ejemplo `C:\VodkaLowSpec\`.
2. **Abre `vodka-launcher.exe`** y elige la carpeta del juego (donde está `game_scarlett_master.exe`). Los mejores ajustes para tu PC se eligen solos.
3. **Pulsa `Preparar todo`.** Descarga los componentes que necesita tu tarjeta y prepara los shaders. Solo hace falta la primera vez y puede tardar varios minutos.
4. **Pulsa `Jugar`.**

> **El primer arranque es más lento.** El juego se queda unos minutos en el menú terminando de preparar los gráficos. No se ha colgado: espera a que termine antes de cargar tu partida. Las siguientes veces abre mucho más rápido.

Si Windows muestra el aviso de SmartScreen, es normal en programas de código abierto sin firma comercial. Comprueba primero el [SHA-256](#comprobar-la-descarga) y pulsa **Más información → Ejecutar de todas formas**.

### ¿Qué opción elijo?

| Opción | Para quién |
| :--- | :--- |
| **`Recomendado`** | Casi todo el mundo. El mejor equilibrio entre imagen y fluidez para tu PC. |
| **`Más FPS`** | Si prefieres fluidez, con un poco menos de detalle. |
| **`Mejor imagen`** | Si te sobra rendimiento y quieres más detalle y distancia. |
| **`Ajustar a mano`** | Para cambiar resolución, reescalado, sombras o el límite de FPS (30 de serie). |
| **`Usar ajustes seguros`** | Solo si el juego se cierra o no arranca. Baja la calidad para usar menos memoria. |

El indicador de memoria avisa si los ajustes que elegiste son demasiado para tu tarjeta.

---

## Novedades de `v1.5.0`

- **Más FPS en zonas densas, sin bajar la calidad.** El motor agrupa mejor la geometría en tarjetas sin Mesh Shaders. En una RX 5600 XT sube **hasta un 20 % aproximadamente** en las zonas con más carga.
- **Ramas que parpadeaban a media distancia: corregido.** Los objetos muy grandes ya no pierden partes al dibujarse.
- **7 shaders optimizados nuevos** para edificios, terreno y vegetación. El paquete pasa a `322` archivos.
- **Menos trabajo por fotograma** al enviar órdenes a la tarjeta, y memoria de video más estable ante bajones momentáneos.
- **Launcher más sencillo, en 12 idiomas:**
  - Detecta tu PC y aplica los ajustes recomendados sin pisar los que ya hayas cambiado.
  - `Preparar todo` descarga los componentes y prepara los shaders en un solo paso.
  - `Traer mis partidas` encuentra y copia las partidas de tu versión anterior.
  - Si una tarjeta no probada falla con la mejora de geometría, vuelve sola al modo seguro.
- **Tu caché de shaders sigue sirviendo** si actualizas desde una versión LowSpec anterior.

### Rendimiento medido

RX 5600 XT 6 GB, i5-10400F, 16 GB de RAM. `1664×936`, HLX FSR 4 Full en Calidad, sin generación de fotogramas. Recorridos parecidos, no idénticos, así que las cifras son aproximadas.

| Carga de la escena | `v1.4.1` | `v1.5.0` | Mejora |
| :--- | :---: | :---: | :---: |
| Densa (6000–7000 dibujos) | 25,6 FPS | **28,3 FPS** | +2,7 FPS (11 %) |
| Muy densa (7000–8000) | 23,9 FPS | **28,9 FPS** | +5,0 FPS (21 %) |
| Extrema (más de 8000) | 22,7 FPS | **26,6 FPS** | +3,9 FPS (17 %) |

### ¿Mi tarjeta aprovecha la mejora de geometría?

| Tarjeta | Estado |
| :--- | :--- |
| **RX 5600 XT** | Probada. Se activa sola. |
| **RX 5600, 5700, 5700 XT · GTX 1060 6 GB, 1070, 1070 Ti, 1080, 1080 Ti** | Se activa sola, **todavía sin probar**. Si falla, vuelve al modo seguro. |
| **Tarjetas de 3–4 GB** | Usan valores seguros, como en `v1.4.1`. |
| **RTX, GTX 16, RX 6000 o posteriores** | No la necesitan: tienen Mesh Shaders propios. |

Si tienes una de las tarjetas sin probar, cuéntanos cómo te va en [Issues](https://github.com/sazory28/vodka-nomesh-lowspec/issues).

---

## Actualizar desde una versión anterior

El ZIP nunca incluye ni toca `data\` (partidas, fotos y ajustes del juego), `cache\`, `mods\`, `launcher-config.json`, `bindings.ini` ni los componentes descargados.

**Encima de tu carpeta de siempre (lo más cómodo)**

1. Cierra el juego y el launcher. Por precaución, copia tu carpeta `data\` a otro sitio.
2. Borra solo la carpeta `shader-replace\` antigua.
3. Extrae el ZIP en esa misma carpeta y acepta reemplazar los archivos.
4. Abre `vodka-launcher.exe`. Tus ajustes se conservan; para usar los nuevos, pulsa **`Recomendado`**.

**En una carpeta nueva**

Extrae el ZIP, abre el launcher y pulsa **`Traer mis partidas`**. Para no preparar los shaders otra vez, copia también tu carpeta `cache\` antes de abrirlo.

---

## HLX FSR 4 (opcional)

[HelixSR](https://github.com/lonewolf0622/HelixSR) lleva el reescalado FSR 4.1.2 a tarjetas sin soporte oficial (RX 5500–5700 XT, RX 6000, GTX 10/16). No va dentro del ZIP: el launcher lo descarga y comprueba su SHA-256. Con la opción `Recomendado`, `Preparar todo` ya lo instala si le conviene a tu tarjeta. También puedes instalarlo desde `Componentes`.

---

## Comprobar la descarga

```powershell
Get-FileHash vodka-nomesh-lowspec-v1.5.0-win64.zip -Algorithm SHA256
```

Compara el resultado con el `SHA256SUMS.txt` publicado en la página del lanzamiento.

---

## English

### Coming from another version? Your saves are safe

They are still in the `data` folder of your previous version. Open the new launcher and press **`Bring my saves`**. **Do not delete the old folder until you see your saves in the new one.**

### Start playing

1. Download `vodka-nomesh-lowspec-v1.5.0-win64.zip` from [Releases](https://github.com/sazory28/vodka-nomesh-lowspec/releases) and extract **all of it** to a folder.
2. Open `vodka-launcher.exe` and pick your game folder. The best settings for your PC are chosen automatically.
3. Press **`Prepare everything`**. It downloads the components your card needs and prepares the shaders. This is only needed the first time and can take several minutes.
4. Press **Play**.

> **The first start is slower.** The game stays in the menu for a few minutes while it finishes preparing graphics. It has not frozen: wait for it to finish before loading your save.

If the game crashes or does not start, press **`Use safe settings`**.

### What's new in `v1.5.0`

- **More FPS in dense areas at the same quality**, thanks to better geometry batching on cards without Mesh Shaders: up to about 20 % on an RX 5600 XT in the heaviest areas.
- **Fixed branches flickering at medium distance.** Very large objects no longer lose parts when drawn.
- **7 new optimized shaders** for buildings, terrain and foliage (`322` files in total).
- **Less per-frame submission work** and steadier video memory during brief budget drops.
- **Simpler launcher in 12 languages**: automatic settings, one-step setup, save import, and an automatic return to safe mode if an untested card fails.
- **Your existing shader cache still works** when updating from an earlier LowSpec version.

| Scene load (RX 5600 XT 6 GB) | `v1.4.1` | `v1.5.0` | Gain |
| :--- | :---: | :---: | :---: |
| Dense (6000–7000 draws) | 25.6 FPS | **28.3 FPS** | +2.7 FPS (11 %) |
| Very dense (7000–8000) | 23.9 FPS | **28.9 FPS** | +5.0 FPS (21 %) |
| Extreme (above 8000) | 22.7 FPS | **26.6 FPS** | +3.9 FPS (17 %) |

*Approximate figures: similar, not identical, routes. `1664×936`, HLX FSR 4 Full at Quality, no frame generation.*

**Geometry batching by card:** tested on the RX 5600 XT. It turns on automatically but is **untested** on the RX 5600/5700/5700 XT and GTX 1060 6 GB/1070/1070 Ti/1080/1080 Ti. Cards with 3–4 GB keep safe values. RTX, GTX 16 and RX 6000 or newer do not need it.

### Updating

The ZIP never contains or touches `data\`, `cache\`, `mods\`, `launcher-config.json`, `bindings.ini` or downloaded components. Close the game and launcher, back up `data\`, delete only the old `shader-replace\` folder, and extract the ZIP over your existing folder. Your settings are kept; press **Recommended** to use the new ones.

---

## Compilar desde el código fuente / Build from Source

Requisitos: Rust (`cargo`), MSVC Build Tools + Windows 10/11 SDK (`dxc.exe`), Node.js (`npm`).

```powershell
# 1. Compilar el motor vodka.exe (Fat LTO)
$env:VODKA_BUILD_ID = "lowspec-1.5.0"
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
