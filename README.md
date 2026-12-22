# VODKA NoMesh LowSpec `v1.6.0`

**Edición optimizada de VODKA NoMesh para tarjetas de 4–8 GB y tarjetas sin Mesh Shaders (AMD Radeon RX, NVIDIA GeForce GTX/RTX, Intel Arc y APUs)**
*Optimized VODKA NoMesh edition for 4–8 GB GPUs and GPUs without hardware Mesh Shaders. [English below](#english).*

> Basado en **VODKA NoMesh `v0.8.6`** ([cgz12345/larp-nomesh-patch](https://github.com/cgz12345/larp-nomesh-patch)) con backports selectivos de **VODKA** ([skuza-oss/vodka](https://github.com/skuza-oss/vodka)) y **VODKA Legacy** ([cgz12345/vodka-legacy](https://github.com/cgz12345/vodka-legacy)), bajo licencia **GNU GPLv3**.
> **Este repositorio y sus lanzamientos NO contienen archivos del juego, partidas guardadas, cachés de shaders ni DLLs propietarias de terceros.** Necesitas tu propia copia del juego.

### ¿Vienes de otra versión? Tus partidas no se borran

Están en la carpeta `data` de tu versión anterior. Abre el launcher nuevo y pulsa **`Traer mis partidas`**, o sigue la guía [COMO-CONSERVAR-TUS-PARTIDAS.txt](COMO-CONSERVAR-TUS-PARTIDAS.txt). **No borres la carpeta antigua hasta ver tus partidas en la nueva.**

---

## Empezar a jugar

1. **Descarga** `vodka-nomesh-lowspec-v1.6.0-win64.zip` desde [Releases](https://github.com/sazory28/vodka-nomesh-lowspec/releases) y extráelo **completo** en una carpeta, por ejemplo `C:\VodkaLowSpec\`.
2. **Abre `vodka-launcher.exe`** y elige la carpeta del juego (donde está `game_scarlett_master.exe`). Los mejores ajustes para tu PC se eligen solos.
3. **Pulsa `Preparar todo`.** Descarga los componentes que necesita tu tarjeta y prepara los shaders. Puede tardar varios minutos. Después, el launcher solo lo repite si una versión nueva lo necesita.
4. **Pulsa `Jugar`.**

> **La primera carga es más lenta.** El juego termina de preparar los gráficos en el menú y en la pantalla de carga. No se ha colgado: déjalo terminar. Las siguientes veces abre mucho más rápido.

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

## Novedades de `v1.6.0`

- **Luz más estable, sin trazado de rayos.** En interiores ya no cambia de color y brillo al girar la cámara. En exteriores, las sombras no se oscurecen al dejar de ver el cielo.
- **Titileo de la imagen con FSR: corregido.**
- **Rayas en las ventanas en gráficas AMD: corregidas.** Comprobado en una RX 5600 XT.
- **Paneles F9 y F10 nuevos**, más claros y en 13 idiomas. Un aviso los recuerda al entrar al juego.
- **Actualización desde el launcher.** Avisa cuando hay versión nueva y la instala con un botón, sin tocar tus partidas.
- **Los shaders se preparan solos después de actualizar**, únicamente si la versión nueva lo necesita.
- **Preparación rápida o completa** al cargar el juego, a tu elección.

> **Esta versión prepara los shaders otra vez, una sola vez.** El launcher empieza solo al abrirlo si conservas tu carpeta. Déjalo terminar antes de jugar.

Los cambios de versiones anteriores están en [CHANGELOG.md](CHANGELOG.md).

### Teclas dentro del juego

| Tecla | Qué hace |
| :--- | :--- |
| **F10** | Abre y cierra los ajustes. |
| **F9** | Muestra los FPS y el rendimiento. Púlsala otra vez para ver más datos y otra para ocultarlos. |

### ¿Preparación rápida o completa?

Se elige en el launcher y se hace dentro del juego, en la pantalla de carga. Es distinta de `Preparar shaders`.

| Opción | Qué hace |
| :--- | :--- |
| **`Rápida`** (de serie) | Prepara lo que más se usa. En lugares nuevos puede haber algún tirón la primera vez. |
| **`Completa`** | Prepara casi todo para evitar tirones en lugares nuevos. Solo la primera vez puede tardar más de 20 minutos, según tu PC. Se repite en parte si cambias el controlador de la gráfica o si una versión cambia los shaders. |

### ¿Mi tarjeta aprovecha la mejora de geometría?

| Tarjeta | Estado |
| :--- | :--- |
| **RX 5600 XT** | Probada. Se activa sola. |
| **RX 5600, 5700, 5700 XT · GTX 1060 6 GB, 1070, 1070 Ti, 1080, 1080 Ti** | Se activa sola, **todavía sin probar**. Si falla, vuelve al modo seguro. |
| **Tarjetas de 3–4 GB** | Usan valores seguros, como en `v1.4.1`. |
| **RTX, GTX 16, RX 6000 o posteriores** | No la necesitan: tienen Mesh Shaders propios. |

Si tienes una de las tarjetas sin probar, cuéntanos cómo te va en [Issues](https://github.com/sazory28/vodka-nomesh-lowspec/issues).

---

## Actualizar

El ZIP nunca incluye ni toca `data\` (partidas, fotos y ajustes del juego), `cache\`, `mods\`, `launcher-config.json`, `bindings.ini` ni los componentes descargados.

**Desde la `v1.6.0`: con un botón**

El launcher avisa cuando hay una versión nueva. Pulsa **`Actualizar y reiniciar`**: la descarga, comprueba su SHA-256 y la instala. Si algo falla, deja la versión que tenías.

**Desde la `v1.5.0` o anterior: a mano, una última vez**

1. Cierra el juego y el launcher. Por precaución, copia tu carpeta `data\` a otro sitio.
2. En tu carpeta de siempre, borra solo `shader-replace\`.
3. Extrae ahí el ZIP y acepta reemplazar los archivos.
4. Abre `vodka-launcher.exe` y deja que prepare los shaders. Tus ajustes se conservan.

**En una carpeta nueva**

Extrae el ZIP, abre el launcher y pulsa **`Traer mis partidas`**. No borres la carpeta antigua hasta ver tus partidas.

---

## HLX FSR 4 (opcional)

[HelixSR](https://github.com/lonewolf0622/HelixSR) lleva el reescalado FSR 4.1.2 a tarjetas sin soporte oficial (RX 5500–5700 XT, RX 6000, GTX 10/16). No va dentro del ZIP: el launcher lo descarga y comprueba su SHA-256. Con la opción `Recomendado`, `Preparar todo` ya lo instala si le conviene a tu tarjeta. También puedes instalarlo desde `Componentes`.

---

## Comprobar la descarga

```powershell
Get-FileHash vodka-nomesh-lowspec-v1.6.0-win64.zip -Algorithm SHA256
```

Compara el resultado con el `SHA256SUMS.txt` publicado en la página del lanzamiento.

---

## English

### Coming from another version? Your saves are safe

They are still in the `data` folder of your previous version. Open the new launcher and press **`Bring my saves`**. **Do not delete the old folder until you see your saves in the new one.**

### Start playing

1. Download `vodka-nomesh-lowspec-v1.6.0-win64.zip` from [Releases](https://github.com/sazory28/vodka-nomesh-lowspec/releases) and extract **all of it** to a folder.
2. Open `vodka-launcher.exe` and pick your game folder. The best settings for your PC are chosen automatically.
3. Press **`Prepare everything`**. It downloads the components your card needs and prepares the shaders. It can take several minutes. After that, the launcher only repeats it if a new version needs it.
4. Press **Play**.

> **The first load is slower.** The game finishes preparing graphics in the menu and on the loading screen. It has not frozen: let it finish.

If the game crashes or does not start, press **`Use safe settings`**.

### What's new in `v1.6.0`

- **Steadier light, without ray tracing.** Indoors it no longer changes colour and brightness as you turn the camera. Outdoors, the shade no longer darkens when the sky leaves the view.
- **Fixed image shimmering with FSR.**
- **Fixed striped windows on AMD cards.** Checked on an RX 5600 XT.
- **New F9 and F10 panels**, clearer and in 13 languages. F10 opens the settings; F9 shows FPS and performance.
- **Update from the launcher** with one button. Your saves are not touched.
- **Shaders prepare themselves after an update**, only when the new version needs it.
- **Quick or complete preparation** while the game loads. `Quick` (default) prepares what is used most. `Complete` prepares almost everything to avoid stutters in new places; only the first time, it can take more than 20 minutes, depending on your PC.

> **This version prepares the shaders again, just once.** The launcher starts by itself when you open it if you keep your folder. Let it finish before playing.

**Geometry batching by card:** tested on the RX 5600 XT. It turns on automatically but is **untested** on the RX 5600/5700/5700 XT and GTX 1060 6 GB/1070/1070 Ti/1080/1080 Ti. Cards with 3–4 GB keep safe values. RTX, GTX 16 and RX 6000 or newer do not need it.

### Updating

The ZIP never contains or touches `data\`, `cache\`, `mods\`, `launcher-config.json`, `bindings.ini` or downloaded components.

- **From `v1.6.0` on:** the launcher tells you about a new version. Press **`Update and restart`**.
- **From `v1.5.0` or earlier, by hand one last time:** close the game and launcher, back up `data\`, delete only the old `shader-replace\` folder, and extract the ZIP over your usual folder. Then open the launcher and let it prepare the shaders. Your settings are kept.

---

## Compilar desde el código fuente / Build from Source

Requisitos: Rust (`cargo`), MSVC Build Tools + Windows 10/11 SDK (`dxc.exe`), Node.js (`npm`).

```powershell
# 1. Compilar el motor vodka.exe (Fat LTO)
$env:VODKA_BUILD_ID = "lowspec-1.6.0"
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
