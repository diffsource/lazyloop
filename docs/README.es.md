<p align="center"><img src="../assets/logo.png" width="104" alt="Logo de LazyLoop"></p>

<h1 align="center">LazyLoop</h1>

<p align="center"><b>Un pequeño grabador de macros para Windows 11 que ve lo que hay en la pantalla.</b><br>
Graba ratón y teclado, haz clic en imágenes, lee números y deja que varias secuencias funcionen a la vez.</p>

<p align="center">
<a href="../README.md">English</a> ·
<a href="README.de.md">Deutsch</a> ·
<a href="README.fr.md">Français</a> ·
<b>Español</b> ·
<a href="README.ru.md">Русский</a> ·
<a href="README.zh-CN.md">简体中文</a>
</p>

![LazyLoop con una macro grabada, sus pasos y un paso de imagen a la derecha](images/es/main.jpg)

Tú te relajas y LazyLoop repite. Es un solo exe de unos 2,8 MB, escrito en Rust. Sin instalación, sin cuenta y sin telemetría.

## Qué sabe hacer

| | |
| --- | --- |
| **Grabar y editar** | Clics, teclas, texto, desplazamiento, arrastres y giros de cámara se convierten en pasos que puedes cambiar, mover, copiar y desactivar. |
| **Hacer clic en imágenes** | Dibuja un marco alrededor de un botón y LazyLoop hará clic en él aparezca donde aparezca, también en todas las coincidencias a la vez o en otro tamaño. |
| **Hacer clic en texto** | Escribe lo que pone en el botón y LazyLoop hará clic en él, sin captura de pantalla. También funciona si el botón cambia de tamaño o de color. |
| **Ver lo que ve** | La vista en vivo marca con un recuadro todo lo que LazyLoop reconoce y muestra lo seguro que está. Así ves enseguida por qué no se hace clic en algo. |
| **Esperar colores, leer números** | Continúa cuando un punto cambia de color o cuando un contador llega a `500`, `10K` o `2,5M`. |
| **Decidir con Si-entonces** | Un solo paso vigila varias imágenes, textos, colores y números y lanza la secuencia adecuada. |
| **Bucles y contadores** | Repite solo algunos pasos, sal del bucle cuando aparezca una imagen o haz algo extra cada diez veces. |
| **Hacer dos cosas a la vez** | Una secuencia paralela pulsa una tecla cada pocos segundos mientras la principal espera una imagen. Los clics nunca se estorban. |
| **Quedarse en una ventana** | Vincula una macro a un programa. Posiciones e imágenes se escalan si la ventana cambia de tamaño, y las demás ventanas no se tocan. |
| **Desatascarse** | Si hace clic una y otra vez en lo mismo sin que pase nada, la macro vuelve a empezar o lanza la secuencia que elijas. |
| **Funcionar sola** | Repite por número, duración, hasta una hora o sin fin. Empieza según un horario y continúa con la siguiente macro. |
| **Avisar a tu teléfono** | Discord o ntfy te avisa cuando una macro termina, se atasca o pierde su ventana, con una imagen de la ventana si quieres. |
| **Dejarte sitio** | En cuanto usas el ratón o el teclado, la macro se pausa. Continúa tras unos segundos de calma. |
| **Guardar tus configs** | Guarda macros terminadas con sus imágenes en la pestaña Configs, vuelve a cargarlas con un clic y compártelas como archivo. |
| **Estar al día** | Las nuevas versiones se descargan de GitHub, se comprueban con su SHA-256 y se usan desde el próximo inicio. Puedes desactivarlo. |

## Más de cerca

| Si-entonces con números e imágenes | Estadísticas de cada macro |
| :---: | :---: |
| ![Paso Si-entonces con un número y una imagen](images/es/if-then.jpg) | ![Estadísticas con tiempo, detecciones y los últimos 14 días](images/es/stats.jpg) |
| **Ayuda si se atasca, tamaño de ventana, horario** | **Ocho paletas, claras y oscuras** |
| ![Opciones de una macro](images/es/options.jpg) | ![Ajustes con paletas, color de acento y opacidad](images/es/themes.jpg) |
| **Bucles y contadores** | **Vista en vivo: verde es encontrado, naranja no se parece lo suficiente** |
| ![Bucles anidados, un paso de texto y un contador](images/es/loops.jpg) | ![Recuadros en botones y textos reconocidos, con porcentajes](images/es/live.jpg) |

Mientras una macro funciona, una pequeña píldora muestra lo que ocurre y se aparta sola:

<p align="center"><img src="images/es/pill.jpg" width="460" alt="Píldora con botón de parada, paso actual y tiempo restante"></p>

## Primeros pasos

1. Descarga [LazyLoop.exe](https://github.com/diffsource/lazyloop/releases/latest) e inícialo, o [compílalo tú mismo](#compilar).
2. Pulsa **F9**, haz lo que se deba repetir y vuelve a pulsar **F9**.
3. **F10** reproduce y **F10** detiene.

| Tecla | Qué hace |
| --- | --- |
| **F9** | Iniciar y terminar la grabación |
| **F10** | Reproducir y detener |
| Ratón en la esquina superior izquierda | Lo detiene todo al instante |
| Tecla propia por macro | Inicia y detiene esa macro desde cualquier sitio |

Las teclas se cambian en los ajustes, igual que el idioma: inglés, alemán, francés, español, ruso y chino simplificado.

**Hacer clic en un botón en cuanto aparezca:** elige *Añadir paso*, luego *Buscar imagen*, y dibuja un marco alrededor del botón.

**Pulsar una tecla mientras tanto:** elige *+ Nueva* junto a *Principal*, luego *En paralelo, siempre en marcha*, y añade la tecla.

**Repetir solo algunos pasos:** selecciónalos, clic derecho y *Meter en un bucle*.

**Descubrir por qué no se hace clic en algo:** pulsa el ojo de la píldora durante la reproducción.

**Recibir un mensaje:** pega en los ajustes un webhook de Discord o la dirección de un tema de [ntfy.sh](https://ntfy.sh). La dirección se queda en tu PC.

## Conviene saber

- LazyLoop está hecho para **Windows 11**. Otras versiones no están probadas.
- El exe no está firmado. Si Windows te avisa, elige *Más información* y luego *Ejecutar de todas formas*. Smart App Control bloquea por completo los programas sin firmar.
- Los números y textos los lee el reconocimiento de texto de Windows. Si falta, LazyLoop te dice qué añadir. Una letra muy decorativa se encuentra mejor como imagen.
- Un programa con permisos de administrador solo se puede controlar si LazyLoop también los tiene.
- Si un juego devuelve una imagen negra, ponlo en ventana sin bordes en lugar de pantalla completa.
- Algunos programas y juegos no permiten macros. Consulta antes sus reglas.

## Tus datos

Macros, imágenes, ajustes, estadísticas y registro se guardan en `%APPDATA%\LazyLoop`. Si junto al exe hay una carpeta `daten`, LazyLoop usa esa y así es portátil. LazyLoop solo se conecta a Internet para preguntar a GitHub si hay una nueva versión, algo que puedes desactivar en los ajustes, y para enviar los mensajes que tú configures.

*Exportar* guarda una macro con sus imágenes como archivo `.lazyloop`, o todas tus macros a la vez. Un horario llega desactivado, para que nada empiece por sorpresa. Así se inicia una macro directamente:

```powershell
LazyLoop.exe --import "Mi macro.lazyloop" --start "Mi macro"
```

`--tray` inicia LazyLoop sin ventana.

## Compilar

Necesitas [Rust](https://rustup.rs). Después:

```powershell
cargo build --release
```

Se compila y se prueba con la toolchain `stable-x86_64-pc-windows-gnu`, que no necesita Visual Studio.

El exe queda en `target\release`. Rust escribe en el archivo rutas de tu PC, incluido el nombre de tu cuenta. Si vas a compartir el exe, compílalo así:

```powershell
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE\.cargo\registry\src=crates"
cargo build --release
```

`cargo test` ejecuta las pruebas. Nunca envían pulsaciones ni clics reales.

## Colaborar

¿Has encontrado un error o falta algo? [Abre una incidencia](https://github.com/diffsource/lazyloop/issues).

**Las traducciones** están en [`lang`](../lang). Los textos en alemán del código son las claves y cada archivo les asigna un idioma. Una prueba señala los textos que faltan. Este comando dibuja todas las vistas en un idioma y nombra los textos que no caben:

```powershell
$env:LAZYLOOP_LANG = "es"; $env:LAZYLOOP_SHOTS = "$PWD\target\shots"
cargo test -- --ignored --nocapture app::tests::bilder
```

Si LazyLoop te resulta útil, una estrella ayuda a que otros lo encuentren.

## Licencia

[MIT](../LICENSE). Las licencias de las bibliotecas usadas están en [THIRD-PARTY.txt](../THIRD-PARTY.txt).
