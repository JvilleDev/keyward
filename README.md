<div align="center">

<img src="assets/readme/banner.svg" alt="Keyward: tu espacio SSH local-first para macOS y Windows" width="100%">

[![Versión](https://img.shields.io/github/v/release/JvilleDev/keyward?label=versi%C3%B3n&color=7C9BFF)](https://github.com/JvilleDev/keyward/releases/latest)
[![CI](https://github.com/JvilleDev/keyward/actions/workflows/ci.yml/badge.svg)](https://github.com/JvilleDev/keyward/actions/workflows/ci.yml)
![macOS · Apple Silicon](https://img.shields.io/badge/macOS-Apple%20Silicon-1E2532?logo=apple&logoColor=white)
![Windows 10 y 11](https://img.shields.io/badge/Windows-10%20y%2011-0078D4)
![Rust](https://img.shields.io/badge/Rust-1.89%2B-B7410E?logo=rust&logoColor=white)
[![Licencia MIT](https://img.shields.io/badge/licencia-MIT-2E9E6B)](LICENSE)

**Tus hosts, tus claves y tus sesiones SSH, en tu equipo.** Sin cuentas, sin nube y sin telemetría.

[Instalar](#instalar) · [Funciones](#funciones) · [Actualizaciones](#actualizaciones) · [Guía](#guía) · [Desarrollo](#desarrollo)

</div>

![Sesión SSH con los comandos agrupados en bloques y la cabecera del host](assets/readme/terminal.jpg)

## Instalar

GitHub compila cada versión para macOS y Windows; no necesitas Rust ni Xcode.

**macOS** (Apple Silicon), en la Terminal:

```bash
curl -fsSL https://raw.githubusercontent.com/JvilleDev/keyward/main/scripts/install.sh | sh
```

**Windows** (10 1809 o posterior, 64 bits): descarga y ejecuta [**Keyward-Setup-x86_64.exe**](https://github.com/JvilleDev/keyward/releases/latest/download/Keyward-Setup-x86_64.exe). El instalador es de la propia Keyward: instala para tu usuario, sin permisos de administrador, con acceso en el menú Inicio y desinstalación desde **Aplicaciones instaladas**. O desde PowerShell:

```powershell
irm https://raw.githubusercontent.com/JvilleDev/keyward/main/scripts/install.ps1 | iex
```

Los scripts ([macOS](scripts/install.sh), [Windows](scripts/install.ps1)) descargan la última versión y comprueban su suma SHA-256 antes de instalarla en `/Applications` o en `%LOCALAPPDATA%\Programs\Keyward`.

<details>
<summary><b>Descarga manual</b></summary>

<br>

Los archivos están en la [última versión](https://github.com/JvilleDev/keyward/releases/latest): la app de macOS comprimida, el instalador de Windows y `Keyward-windows-x86_64.exe`, el programa suelto que no necesita instalarse. Los builds no llevan firma de un desarrollador registrado (en macOS la firma es ad hoc), así que al bajarlos con el navegador:

- **macOS** marca la app como descargada y no la abre. Tras moverla a Aplicaciones, ejecuta `xattr -dr com.apple.quarantine /Applications/Keyward.app`, o ábrela desde **Ajustes del Sistema → Privacidad y seguridad**.
- **Windows** puede mostrar SmartScreen: **Más información → Ejecutar de todas formas**.

</details>

## Funciones

| Función | Qué hace |
| --- | --- |
| 🗂️ **Inventario** | Hosts con grupos, búsqueda, menú contextual e icono del sistema detectado. |
| 🔑 **Identidades** | Usuario con contraseña o clave privada, cifrados en una bóveda local y reutilizables. |
| 🛡️ **Huellas** | Confirmas cada servidor nuevo; una clave cambiada bloquea la sesión. |
| 🧱 **Bloques de comandos** | Cada comando con su salida, duración y código; plegar, copiar y ver solo errores. |
| 🔢 **Líneas numeradas** | Margen absoluto o relativo, con totales y selección en la barra de la sesión. |
| 🎨 **Temas** | Noche, Día, Nord y Gruvbox; cada host puede tener el suyo. |
| 📈 **Monitor** | CPU, memoria, discos y red de tus servidores Linux, sin instalar nada en ellos. |
| ♻️ **Actualizaciones** | Desde la propia app: descarga la versión nueva, la comprueba y se reemplaza. |

![Inventario de hosts con sus grupos y el panel de detalles](assets/readme/hosts.jpg)

## Actualizaciones

<img src="assets/readme/actualizaciones.jpg" alt="Pantalla de actualizaciones con una versión disponible" width="100%">

En **Actualizaciones** (en macOS, también en el menú **Keyward → Buscar actualizaciones…**):

1. Keyward consulta cuál es la última versión de este repositorio, al abrirse y una vez al día. Se puede desactivar.
2. Al pulsar **Descargar e instalar**, baja el build de tu sistema, comprueba su suma SHA-256 (y la firma en macOS) y que arranca con la versión anunciada.
3. La versión nueva se completa junto a la actual y la reemplaza. Si algo falla antes, la que tenías sigue intacta.
4. **Reiniciar Keyward** abre la nueva. Hasta entonces puedes seguir trabajando.

Nada se instala sin que lo pidas. La suma se publica junto al build: detecta descargas dañadas o alteradas por el camino, pero confías en quien puede publicar en este repositorio. **Ver cambios** abre la versión en GitHub antes de instalarla.

Las copias 0.2 se actualizan a la 0.3 compilándola, como hacían; a partir de ahí descargan.

## Guía

La guía usa los atajos de macOS. En Windows:

| macOS | Windows |
| --- | --- |
| ⌘N, ⌘K, ⌘S, ⌘W | Ctrl+Shift con la misma letra |
| ⌘C, ⌘V, ⌘A en la terminal | Ctrl+Shift con la misma letra (Ctrl solo va al servidor) |
| ⌘C, ⌘V, ⌘A en un campo de texto | Ctrl con la misma letra |
| ⌘↑, ⌘↓ entre comandos | Ctrl+Shift+↑, Ctrl+Shift+↓ |

<details>
<summary><b>Conexiones SSH e identidades</b></summary>

<br>

Cada host se conecta con una **identidad**: al crearlo o editarlo, elige una. Los hosts que usaban el agente SSH o una clave suelta aparecen sin configurar hasta que les asignes una identidad.

En **Identidades**, guarda un nombre, un usuario de SSH y una contraseña o una clave privada. Puedes asignar la misma identidad a varios hosts. Al elegir un archivo de clave, Keyward importa una copia, así que sigue funcionando aunque muevas el original. Si la clave está cifrada, la sesión pide la frase de paso para desbloquearla. Contraseñas y claves se cifran en una bóveda local, separada de los metadatos en SQLite; la clave de la bóveda se guarda en el directorio de Keyward con permisos privados de tu cuenta. Puedes eliminar una identidad cuando ningún host la use; su secreto se borra de la bóveda y tu archivo original no se toca. Las entradas antiguas del Llavero no se modifican.

Si ya tenías una identidad en el Llavero, edítala y vuelve a escribir su contraseña o pulsa **Importar del Llavero…** una sola vez. La importación puede mostrar un permiso de macOS. Las conexiones con la identidad guardada en Keyward leen directamente la bóveda local.

Keyward consulta `~/.ssh/known_hosts` en modo de solo lectura y guarda localmente las huellas que apruebes. Comprueba una huella nueva por un canal confiable antes de aceptarla. Las claves cambiadas y los certificados de servidor no admitidos bloquean la sesión. Si una clave cambió de forma legítima, la pantalla de bloqueo permite olvidar la huella que guardó Keyward, con confirmación; las entradas de `known_hosts` se borran con `ssh-keygen -R`. En **Sesiones**, ⌘W cierra la pestaña activa. Las contraseñas, las claves privadas y las frases de paso no se guardan en SQLite.

</details>

<details>
<summary><b>Terminal: temas, líneas, bloques y prompt</b></summary>

<br>

La terminal de Keyward emula VT y muestra la shell que ejecuta el servidor. Si el servidor configura un prompt como Starship, se verá en la terminal integrada, salvo que el host tenga el prompt unificado.

Con los bloques de comandos o el prompt unificado, Keyward no pide un shell sino que ejecuta [un script](src/prompt.sh) que arranca tu shell de inicio de sesión: muestra el mensaje del día, omite la línea «Last login» y no modifica archivos del servidor (en `zsh` usa un directorio temporal que se borra solo).

Hay cuatro temas: **Noche** (predeterminado), **Día**, **Nord** y **Gruvbox**. El tema predeterminado y el tamaño de texto se eligen en **Apariencia**, en la barra de la sesión, o con el clic derecho sobre la terminal. Cada host puede tener su propio tema, por ejemplo para distinguir producción. El tema define el fondo, el texto, el cursor, la selección y los 16 colores ANSI; los colores de la paleta de 256 o RGB que elija un programa se respetan.

La terminal numera las líneas en un margen (absolutas, relativas al cursor u ocultas, en **Apariencia → Números de línea**): una línea partida cuenta una vez y se marca con `↳`. La barra de la sesión muestra el total, la línea y columna del cursor, las líneas seleccionadas y el tamaño. La numeración sigue aunque el historial (10 000 filas) descarte las más antiguas y vuelve a empezar al limpiarlo; mientras un programa a pantalla completa como `vim` o `htop` ocupa la terminal, el margen queda vacío.

Cada comando se agrupa con su salida en un **bloque** (**Apariencia → Bloques de comandos**). La fila del comando muestra las líneas, la duración y el código de salida, y permite plegar o copiar la salida; un borde a la izquierda marca en rojo los que fallaron. ⌘↑ y ⌘↓ saltan entre comandos, la barra de la sesión permite plegar todo o ver solo los errores, y el clic derecho copia el comando o su salida. Para ello el shell remoto marca cada comando (OSC 133): Keyward lo configura al entrar, igual que el prompt unificado y con sus mismos límites, en `bash` 4.4 o posterior y `zsh` (`fish` 4 ya las envía). Se aplica desde la siguiente conexión, una vez detectado el sistema del host (nunca en Windows), y no alcanza a `sudo su` ni a un `ssh` anidado, cuya salida queda dentro del bloque que los abrió.

Sobre la terminal, la **cabecera del host** muestra CPU, memoria, disco y el ritmo de salida, plegada en una franja o completa (**Apariencia → Cabecera del host**, donde también se oculta). Las lecturas se toman cada 10 segundos en un canal aparte de la misma conexión, solo en servidores Linux, y corresponden siempre al host de la sesión, aunque dentro entres en otro con `ssh`. Con la cabecera oculta no se consulta nada.

**Prompt unificado**, al editar un host, muestra `usuario@equipo:carpeta$` en `bash` y `zsh` desde la siguiente conexión (en rojo para `root`). Un tema de prompt como Powerlevel10k sigue mandando, no llega a `sudo su` ni a un `ssh` anidado, y no debe activarse en equipos sin `sh`, como Windows o routers.

En la terminal puedes seleccionar arrastrando, con doble clic (palabra) o triple clic (línea), y usar ⌘C, ⌘V y ⌘A.

</details>

<details>
<summary><b>Grupos, sistema y menú contextual</b></summary>

<br>

**Nuevo grupo** crea un grupo, aunque todavía no tenga hosts. Al abrirlo solo ves sus hosts y puedes renombrarlo o eliminarlo; al eliminarlo, sus hosts se conservan sin grupo. Los grupos no se anidan.

Tras el primer acceso correcto (por terminal o desde el monitor), Keyward ejecuta `uname -s && cat /etc/os-release || ver` en un canal aparte para mostrar el icono y el color del sistema. Se vuelve a detectar si cambias la dirección o el puerto.

Con el clic derecho (o ⌃ clic) tienes las acciones de cada elemento: en **Hosts**, conectar, editar, duplicar, asignar grupo, copiar y eliminar; en los grupos y tarjetas de **Monitor**, sus propias acciones; en **Sesiones**, copiar, pegar, seleccionar todo, limpiar el historial y gestionar pestañas. Se maneja también con las flechas, Intro y Escape.

</details>

<details>
<summary><b>Monitor</b></summary>

<br>

La pantalla **Monitor** muestra CPU, memoria, swap, discos, carga, red y tiempo encendido de todos los hosts Linux, sin instalar nada en ellos. Solo consulta mientras está abierta: mantiene una conexión por host y lee cada 10 segundos.

No pide confirmaciones. Un host con una huella sin verificar necesita una primera conexión desde **Hosts**, y las claves con frase de paso no se pueden monitorizar. Si falla la red, reintenta cada 30 segundos; si se rechaza la clave del servidor o las credenciales, se detiene hasta que pulses **Reintentar**, para no provocar un bloqueo por intentos fallidos.

</details>

## Tus datos

Los hosts se guardan en `keyward.sqlite3`, dentro de `~/Library/Application Support/Keyward` en macOS y `%APPDATA%\Keyward` en Windows; la base contiene metadatos de conexión y los secretos van cifrados en la bóveda. En macOS la bóveda se protege con permisos privados de tu cuenta; en Windows hereda los de tu perfil de usuario. Keyward solo se conecta a tus servidores y, para las actualizaciones, a GitHub.

## Pendiente

Leer el inventario de OpenSSH (`~/.ssh/config`), abrir hosts en Warp, administrar claves SSH, SFTP y túneles.

## Desarrollo

```bash
cargo run
```

```bash
cargo test
```

Compilar requiere [Rust](https://rustup.rs) 1.89 o posterior; en macOS, además, Xcode con Metal Toolchain (`xcodebuild -downloadComponent MetalToolchain`), y en Windows, las herramientas de C++ de Visual Studio.

Para instalar en macOS la copia de trabajo, ejecuta `./scripts/install-macos.sh`: compila en release, firma `Keyward.app` de forma ad hoc y reemplaza la que haya en `/Applications`. `scripts/package-macos.sh` y `scripts/package-windows.ps1` generan en `target/dist` los archivos que publica una versión. El instalador de Windows es el mismo programa: se comporta como tal cuando su nombre lleva `Setup`, o con `--install` (`--quiet` sin ventana, `--desktop`, `--dir carpeta`); `--uninstall` lo deshace. Para ver su ventana en macOS, en una compilación de desarrollo: `KEYWARD_DEV_SETUP="$(mktemp -d)" cargo run -- --install`.

Para probar la interfaz con una base separada, ejecuta `KEYWARD_DEV_DATA_DIR="$(mktemp -d)" cargo run`. Esta opción, como `KEYWARD_DEV_UPDATE_REPO`, `KEYWARD_DEV_UPDATE_DIR` y `KEYWARD_DEV_UPDATE_DEST` para ensayar actualizaciones contra otro repositorio, solo existe en compilaciones de desarrollo.

### Publicar una versión

1. Sube `version` en `Cargo.toml`, ejecuta `cargo test` para actualizar `Cargo.lock` y confirma el cambio.
2. Crea una etiqueta anotada cuyo mensaje sean las notas: `git tag -a v0.3.0`.
3. `git push origin main v0.3.0`. [GitHub Actions](.github/workflows/release.yml) prueba y compila en macOS y Windows y publica la versión con sus archivos; las copias instaladas la encontrarán.

La etiqueta debe coincidir con la versión de `Cargo.toml`. Los nombres de los archivos publicados no deben cambiar, y `scripts/install-macos.sh` es lo que ejecutan las copias 0.2 para actualizarse.

El plan y las decisiones pendientes se gestionan con `bd list`. Los issues viven en una base Dolt local; `.beads/issues.jsonl` es una exportación, no una copia completa de dicha base.

## Licencia

[MIT](LICENSE). Usa [GPUI](https://github.com/zed-industries/zed) (Apache 2.0), la fuente [Inter](https://rsms.me/inter/) (OFL) e iconos de [Simple Icons](https://simpleicons.org); los logotipos de sistemas operativos son marcas de sus dueños. Textos en [`licenses/`](licenses).
